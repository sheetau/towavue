//! Match the premultiplied texel-area filter in egui-directx11's mipmap.hlsl.
//! Odd sizes integrate the final row and column instead of truncating them.
use egui::{Color32, ColorImage};

pub(super) fn reduce(mut image: ColorImage, levels: u8) -> ColorImage {
    for _ in 0..levels {
        let [width, height] = image.size;
        if [width, height] == [1, 1] {
            break;
        }
        let [w, h] = image.size.map(|v| (v / 2).max(1));
        let mut pixels = Vec::with_capacity(w * h);
        if width == w * 2 && height == h * 2 {
            for rows in image.pixels.chunks_exact(width * 2) {
                let (top, bottom) = rows.split_at(width);
                for (a, b) in top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0) {
                    let channel = |c: usize| {
                        ((u16::from(a[0][c])
                            + u16::from(a[1][c])
                            + u16::from(b[0][c])
                            + u16::from(b[1][c])
                            + 2)
                            / 4) as u8
                    };
                    pixels.push(Color32::from_rgba_premultiplied(
                        channel(0),
                        channel(1),
                        channel(2),
                        channel(3),
                    ));
                }
            }
        } else {
            let horizontal: Vec<_> = (0..w).map(|x| weights(x, width, w)).collect();
            for y in 0..h {
                let rows = weights(y, height, h);
                for columns in &horizontal {
                    let mut sum = [0_u64; 4];
                    for (sy, wy) in rows {
                        if wy == 0 {
                            break;
                        }
                        for &(sx, wx) in columns {
                            if wx == 0 {
                                break;
                            }
                            let p = image.pixels[sy * width + sx];
                            for (c, acc) in sum.iter_mut().enumerate() {
                                *acc += u64::from(p[c]) * wx * wy;
                            }
                        }
                    }
                    let total = (width * height) as u64;
                    let [r, g, b, a] = sum.map(|s| ((s + total / 2) / total) as u8);
                    pixels.push(Color32::from_rgba_premultiplied(r, g, b, a));
                }
            }
        }
        image = ColorImage::new([w, h], pixels);
    }
    image
}

fn weights(index: usize, source: usize, destination: usize) -> [(usize, u64); 3] {
    let begin = index * source;
    let end = begin + source;
    std::array::from_fn(|offset| {
        let sample = begin / destination + offset;
        let start = sample * destination;
        (
            sample,
            end.min(start + destination)
                .saturating_sub(begin.max(start)) as u64,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn odd_edges_and_transparency_enter_the_same_premultiplied_filter() {
        for size in [[3, 1], [1, 3], [5, 7], [4, 4], [108, 61]] {
            let mut image = ColorImage::filled(size, Color32::TRANSPARENT);
            let width = size[0];
            for row in image.pixels.chunks_exact_mut(width) {
                row[width - 1] = Color32::RED;
            }
            let color = reduce(image, 20).pixels[0];
            assert!(color.r().abs_diff((255. / width as f32).round() as u8) <= 1);
            assert_eq!(color.a(), color.r());
            assert_eq!(color.g(), 0);
        }
    }
}
