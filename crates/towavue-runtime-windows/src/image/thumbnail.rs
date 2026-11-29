//! Box reduction for straight-alpha thumbnail pixels. Streaming callers retain
//! one row of sums and the bounded output, regardless of source height.
use crate::PreviewImage;

pub(crate) struct Rows {
    columns: Vec<std::ops::Range<usize>>,
    sums: Vec<[u64; 4]>,
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    source_height: u32,
    next_y: u32,
    reverse_y: bool,
    end: u32,
    rows: u32,
}

impl Rows {
    pub(crate) fn new(sw: u32, sh: u32, width: u32, height: u32) -> Self {
        Self::oriented(sw, sh, width, height, false, false)
    }
    pub(crate) fn oriented(
        sw: u32,
        sh: u32,
        width: u32,
        height: u32,
        reverse_x: bool,
        reverse_y: bool,
    ) -> Self {
        debug_assert!(width > 0 && height > 0 && width <= sw && height <= sh);
        let edge = |x| boundary(x, sw, width, reverse_x) as usize;
        Self {
            columns: (0..width).map(|x| edge(x)..edge(x + 1)).collect(),
            sums: vec![[0; 4]; width as usize],
            pixels: Vec::with_capacity(width as usize * height as usize * 4),
            width,
            height,
            source_height: sh,
            next_y: 0,
            reverse_y,
            end: boundary(1, sh, height, reverse_y),
            rows: 0,
        }
    }
    /// Rows may be sampled by a bounded-I/O decoder; include the last row
    /// of each output bin so the row of sums can be emitted in order.
    pub(crate) fn push(&mut self, y: u32, mut pixel: impl FnMut(usize) -> [u8; 4]) {
        self.rows += 1;
        for (range, sum) in self.columns.iter().zip(&mut self.sums) {
            for x in range.clone() {
                let [r, g, b, a] = pixel(x);
                let a = u64::from(a);
                sum[0] += u64::from(r) * a;
                sum[1] += u64::from(g) * a;
                sum[2] += u64::from(b) * a;
                sum[3] += a;
            }
        }
        if y + 1 != self.end {
            return;
        }
        for (range, sum) in self.columns.iter().zip(&mut self.sums) {
            let n = range.len() as u64 * u64::from(self.rows);
            let a = sum[3];
            for &v in &sum[..3] {
                self.pixels.push(((v + a / 2) / a.max(1)) as u8);
            }
            self.pixels.push(((a + n / 2) / n) as u8);
            *sum = [0; 4];
        }
        self.rows = 0;
        self.next_y += 1;
        if self.next_y < self.height {
            self.end = boundary(
                self.next_y + 1,
                self.source_height,
                self.height,
                self.reverse_y,
            );
        }
    }
    pub(crate) fn finish(self) -> PreviewImage {
        debug_assert_eq!(self.next_y, self.height);
        PreviewImage {
            width: self.width,
            height: self.height,
            rgba: self.pixels.into(),
        }
    }
}

// Reflect rounded cell boundaries as well as pixels when applying EXIF orientation.
fn boundary(i: u32, source: u32, target: u32, reverse: bool) -> u32 {
    let product = u64::from(i) * u64::from(source);
    if reverse {
        product.div_ceil(u64::from(target)) as u32
    } else {
        (product / u64::from(target)) as u32
    }
}

#[cfg(test)]
pub(crate) fn reference(image: image::RgbaImage) -> image::RgbaImage {
    let (sw, sh) = image.dimensions();
    let scaled = image::DynamicImage::ImageRgba8(image.clone())
        .resize(240, 160, image::imageops::FilterType::Nearest)
        .into_rgba8();
    let (w, h) = scaled.dimensions();
    if w >= sw && h >= sh {
        return scaled;
    }
    image::RgbaImage::from_fn(w, h, |x, y| {
        let mut sums = [0u64; 4];
        let mut count = 0u64;
        for sy in y * sh / h..(y + 1) * sh / h {
            for sx in x * sw / w..(x + 1) * sw / w {
                let px = image.get_pixel(sx, sy);
                let alpha = u64::from(px[3]);
                for c in 0..3 {
                    sums[c] += u64::from(px[c]) * alpha;
                }
                sums[3] += alpha;
                count += 1;
            }
        }
        image::Rgba(std::array::from_fn(|c| {
            if c == 3 {
                ((sums[3] + count / 2) / count) as u8
            } else {
                ((sums[c] + sums[3] / 2) / sums[3].max(1)) as u8
            }
        }))
    })
}
