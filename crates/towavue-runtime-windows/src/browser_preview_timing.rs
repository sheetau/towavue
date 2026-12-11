use super::*;

#[test]
#[ignore = "release browser-cache timing on generated files"]
fn browser_cache_viewport_timing() {
    use std::time::{Duration, Instant};
    let root = std::env::temp_dir().join(format!("towavue-viewport-{}", std::process::id()));
    fs::create_dir(&root).expect("fresh fixture");
    let source = root.join("template.bmp");
    image::RgbImage::from_fn(720, 480, |x, y| {
        image::Rgb([x as u8, y as u8, (x ^ y) as u8])
    })
    .save(&source)
    .expect("save template");
    let paths: Vec<_> = (0..64)
        .map(|i| {
            let path = root.join(format!("frame-{i}.bmp"));
            fs::copy(&source, &path).expect("copy template");
            (path, MediaKind::Image)
        })
        .collect();
    for sample in 0..5 {
        let store = PreviewCache::new(root.join(format!("cache-{sample}"))).expect("preview cache");
        let disk = store.root.join("browser-v1");
        fs::create_dir_all(&disk).expect("seed directory");
        for i in 0..1200 {
            fs::write(disk.join(format!("seed-{i}.rgba")), [0; 32]).expect("seed record");
        }
        for pass in ["generate", "revisit", "restart"] {
            let cache = if pass == "restart" {
                PreviewCache::new(store.root.clone()).expect("fresh cache memory")
            } else {
                store.clone()
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let loader = crate::PreviewLoader::new(cache, move || {
                let _ = tx.send(());
            })
            .expect("preview worker");
            let start = Instant::now();
            loader.request_prioritized(paths.clone(), 16);
            let mut done = 0;
            let mut times = [Duration::ZERO; 3];
            while done < paths.len() {
                rx.recv_timeout(Duration::from_secs(30))
                    .expect("worker notification");
                for item in loader.take_completed() {
                    assert!(item.result.is_ok());
                    done += 1;
                    if let Some(n) = [1, 16, 64].iter().position(|n| *n == done) {
                        times[n] = start.elapsed();
                    }
                }
            }
            let last = disk.join(format!(
                "{}.rgba",
                cache_key(&paths.last().expect("last frame").0, "browser-v1")
                    .expect("source identity")
            ));
            while !last.exists() {
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(1));
            }
            // A subsequent worker request is a barrier for pending disk maintenance.
            loader.request_warming(paths[0].0.clone(), MediaKind::Image);
            while loader.take_warmed().is_none() {
                rx.recv_timeout(Duration::from_secs(30))
                    .expect("warming barrier");
            }
            eprintln!(
                "BROWSER sample={sample} pass={pass} first_us={} visible_us={} all_us={} flushed_us={}",
                times[0].as_micros(),
                times[1].as_micros(),
                times[2].as_micros(),
                start.elapsed().as_micros()
            );
        }
    }
    fs::remove_dir_all(root).expect("remove fixture");
}
