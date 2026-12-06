use super::*;
use towavue_core::ImageColor;

pub(super) fn apply(
    frame: &mut DecodedImageFrame,
    color: ImageColor,
    cancelled: &impl Fn() -> bool,
) -> Result<(), ImageEditError> {
    let mut curve = std::array::from_fn::<_, 256, _>(|index| index as u8);
    if color.points() != [(0, 0), (255, 255)] {
        // Sample the export filter itself so its spline quantization and
        // endpoint handling agree byte-for-byte at all 256 possible inputs.
        let ramp = DecodedImageFrame {
            width: 256,
            height: 1,
            rgba: curve.iter().flat_map(|&v| [v, v, v, 255]).collect(),
            delay: frame.delay,
        };
        let curve_only = ImageColor::new(color.points(), 100).expect("validated curve");
        let ops = [EditOperation::AdjustColor(curve_only)];
        let filtered = ImageEditRenderer::new(&ops).render_filtered(&ramp, &ops, cancelled)?;
        for (entry, pixel) in curve.iter_mut().zip(filtered.rgba.as_chunks::<4>().0) {
            *entry = pixel[0];
        }
    }
    let saturation = i32::from(color.saturation());
    for block in frame.rgba.chunks_mut(64 * 1024) {
        if cancelled() {
            return Err(Text::ImageEditCancelled.into());
        }
        let pixels = block.as_chunks_mut::<4>().0;
        if saturation == 100 {
            for [r, g, b, _] in pixels {
                *r = curve[usize::from(*r)];
                *g = curve[usize::from(*g)];
                *b = curve[usize::from(*b)];
            }
        } else {
            for [r, g, b, _] in pixels {
                let [red, green, blue] = [*r, *g, *b].map(|c| i32::from(curve[usize::from(c)]));
                // Same coefficients and single rounding step as the export filter.
                let gray = (2126 * red + 7152 * green + 722 * blue) * (100 - saturation);
                let mix = |c: i32| {
                    ((gray + c * (10000 * saturation) + 500000) / 1000000).clamp(0, 255) as u8
                };
                [*r, *g, *b] = [mix(red), mix(green), mix(blue)];
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn fixture(width: u32, height: u32) -> DecodedImageFrame {
        DecodedImageFrame {
            width,
            height,
            rgba: (0..width * height)
                .flat_map(|i| [i as u8, (i / 7) as u8, (i * 53) as u8, (i * 31) as u8])
                .collect(),
            delay: Duration::from_millis(17),
        }
    }

    #[test]
    fn color_apply_matches_export_for_ordered_edits_and_all_alpha_levels() {
        let frame = fixture(259, 21);
        for saturation in [0, 5, 99, 100, 101, 150, 200] {
            let curve = ImageColor::new(&[(14, 33), (70, 12), (126, 234), (243, 167)], saturation)
                .expect("valid curve fixture");
            let saturation_only = ImageColor::new(&[(0, 0), (255, 255)], saturation)
                .expect("valid saturation fixture");
            for operations in [
                vec![EditOperation::AdjustColor(saturation_only)],
                vec![EditOperation::AdjustColor(curve)],
                vec![
                    EditOperation::RotateClockwise,
                    EditOperation::AdjustColor(curve),
                    EditOperation::AdjustColor(saturation_only),
                ],
            ] {
                let expected = ImageEditRenderer::new(&operations)
                    .render_filtered(&frame, &operations, &|| false)
                    .expect("reference FFmpeg pixels");
                let actual = ImageEditRenderer::new(&operations)
                    .render(&frame, &|| false)
                    .expect("optimized pixels");
                assert_eq!(
                    (actual.width, actual.height, actual.delay),
                    (expected.width, expected.height, expected.delay)
                );
                assert_eq!(actual.rgba.len(), expected.rgba.len());
                let mismatch = actual
                    .rgba
                    .iter()
                    .zip(&expected.rgba)
                    .position(|(a, b)| a != b);
                assert_eq!(
                    mismatch,
                    None,
                    "{operations:?}, differing bytes {:?}",
                    mismatch.map(|i| (actual.rgba[i], expected.rgba[i]))
                );
            }
        }
    }

    #[test]
    #[ignore = "opt-in Release comparison of full-resolution color materialization"]
    fn color_apply_full_resolution_benchmark() {
        let frame = fixture(2600, 3300);
        let mut samples = [Vec::new(), Vec::new()];
        let operations = [EditOperation::AdjustColor(
            ImageColor::new(&[(0, 12), (92, 136), (255, 248)], 135)
                .expect("valid benchmark adjustment"),
        )];
        for run in 0..6 {
            let mut results = Vec::new();
            for mode in [run % 2, 1 - run % 2] {
                let start = Instant::now();
                let mut renderer = ImageEditRenderer::new(&operations);
                let result = if mode == 0 {
                    renderer
                        .render_filtered(&frame, &operations, &|| false)
                        .expect("reference benchmark pixels")
                } else {
                    renderer
                        .render(&frame, &|| false)
                        .expect("optimized benchmark pixels")
                };
                if run > 0 {
                    samples[mode].push(start.elapsed());
                }
                results.push(result);
            }
            assert!(results[0] == results[1]);
        }
        for group in &mut samples {
            group.sort_unstable();
        }
        println!(
            "{}x{} curve and 135% saturation, median of five: FFmpeg {:?}, optimized {:?}",
            frame.width, frame.height, samples[0][2], samples[1][2]
        );
    }
}
