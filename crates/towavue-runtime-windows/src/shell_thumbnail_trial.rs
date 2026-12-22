//! Opt-in Gallery/ThumbnailView comparison. No product cache or visible window is used.
use super::*;
use std::os::windows::ffi::OsStrExt;
use std::time::{Instant, SystemTime};
use windows::Win32::{Graphics::Gdi::*, System::Com::*, UI::Shell::*};
use windows::core::{PCWSTR, Result as WinResult};

struct Thumbnail {
    size: (i32, i32),
    rgba: Vec<u8>,
    flags: WTS_CACHEFLAGS,
}

fn thumbnail(
    cache: &IThumbnailCache,
    path: &Path,
    size: u32,
    flags: WTS_FLAGS,
) -> WinResult<Thumbnail> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: all calls run in the test's COM apartment. ISharedBitmap owns the
    // borrowed HBITMAP through GetDIBits. The private compatible DC is released
    // immediately after the copy; Windows retains ownership of the cached bitmap.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
        let mut shared = None;
        let mut returned = WTS_CACHEFLAGS::default();
        cache.GetThumbnail(
            &item,
            size,
            flags,
            Some(&mut shared),
            Some(&mut returned),
            None,
        )?;
        let shared = shared.ok_or_else(windows::core::Error::from_thread)?;
        let size = shared.GetSize()?;
        assert!((1..=4096).contains(&size.cx) && (1..=4096).contains(&size.cy));
        let bitmap = shared.GetSharedBitmap()?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut rgba = vec![0u8; (size.cx * size.cy * 4) as usize];
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            size.cy as u32,
            Some(rgba.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if rows != size.cy {
            return Err(windows::core::Error::from_thread());
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Ok(Thumbnail {
            size: (size.cx, size.cy),
            rgba,
            flags: returned,
        })
    }
}

fn timed<T>(times: &mut Vec<u128>, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = f();
    times.push(start.elapsed().as_micros());
    result
}
fn median(mut times: Vec<u128>) -> u128 {
    times.sort_unstable();
    times[times.len() / 2]
}

#[test]
#[ignore = "uses the Windows Shell thumbnail cache and synthetic media"]
fn shell_thumbnail_size_and_latency_trial() -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: this harness thread balances its own COM initialization after all interfaces drop.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let _apartment = Apartment;
    let cache: IThumbnailCache =
        unsafe { CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER) }?;
    let root = std::env::temp_dir().join(format!(
        "towavue-shell-thumb-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&root)?;
    let source = image::RgbImage::from_fn(1920, 1080, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x ^ y) % 239) as u8])
    });
    let cancel = Cancellation::default();
    for ext in ["jpg", "png", "bmp"] {
        let template = root.join(format!("source.{ext}"));
        source.save(&template)?;
        let store = PreviewCache::new(root.join("app-cache"))?;
        let browser = browser::BrowserCache::new(store).deferred();
        let (mut extract, mut hit, mut generate, mut disk, mut memory) =
            (vec![], vec![], vec![], vec![], vec![]);
        let mut misses = 0;
        let mut returned = (0, 0);
        let mut app_size = (0, 0);
        let mut flags = 0;
        for index in 0..7 {
            let path = root.join(format!("subject-{index}.{ext}"));
            fs::copy(&template, &path)?;
            if thumbnail(&cache, &path, 384, WTS_INCACHEONLY).is_err() {
                misses += 1;
            }
            let fresh = timed(&mut extract, || thumbnail(&cache, &path, 384, WTS_EXTRACT))?;
            let cached = timed(&mut hit, || thumbnail(&cache, &path, 384, WTS_INCACHEONLY))?;
            assert_eq!(fresh.size, cached.size);
            returned = cached.size;
            flags = cached.flags.0;
            let preview = timed(&mut generate, || {
                browser.generate(&path, MediaKind::Image, &cancel)
            })?;
            app_size = (preview.image.width, preview.image.height);
            browser.flush();
            timed(&mut memory, || {
                browser.memory(&browser.key(&path).expect("source cache key"))
            })
            .expect("memory hit");
            timed(&mut disk, || {
                browser.disk(
                    &path,
                    &browser.key(&path).expect("source cache key"),
                    &cancel,
                )
            })
            .expect("disk hit");
        }
        println!(
            "{ext}: cold_misses={misses}/7 requested=384 shell={returned:?} flags={flags} app={app_size:?} median_us shell_extract={} shell_hit={} app_generate={} app_disk={} app_memory={}",
            median(extract),
            median(hit),
            median(generate),
            median(disk),
            median(memory)
        );
    }
    let path = root.join("replacement.png");
    let save = |rgb| image::RgbImage::from_pixel(1080, 1920, image::Rgb(rgb)).save(&path);
    save([255, 0, 0])?;
    let before = thumbnail(&cache, &path, 384, WTS_EXTRACT)?;
    for size in [160, 240, 384, 512] {
        let sample = thumbnail(&cache, &path, size, WTS_EXTRACT)?;
        let fitted = thumbnail(
            &cache,
            &path,
            size,
            WTS_INCACHEONLY | WTS_SCALETOREQUESTEDSIZE,
        )?;
        println!(
            "cache-only fitted request={size} returned={:?} bytes={}",
            fitted.size,
            fitted.rgba.len()
        );
        println!(
            "portrait request={size} returned={:?} bytes={} low_quality={}",
            sample.size,
            sample.rgba.len(),
            (sample.flags.0 & WTS_LOWQUALITY.0) != 0
        );
    }
    save([0, 0, 255])?;
    let file = fs::OpenOptions::new().write(true).open(&path)?;
    file.set_modified(SystemTime::now() + Duration::from_secs(3))?;
    drop(file);
    let cache_only = thumbnail(&cache, &path, 384, WTS_INCACHEONLY).ok();
    let after = thumbnail(&cache, &path, 384, WTS_EXTRACT)?;
    let center = |thumb: &Thumbnail| {
        let i = ((thumb.size.1 / 2 * thumb.size.0 + thumb.size.0 / 2) * 4) as usize;
        [thumb.rgba[i], thumb.rgba[i + 1], thumb.rgba[i + 2]]
    };
    println!(
        "replacement: before={:?} cache_only={:?} extract={:?} size={:?}",
        center(&before),
        cache_only.as_ref().map(center),
        center(&after),
        after.size
    );
    fs::remove_dir_all(root)?;
    Ok(())
}
