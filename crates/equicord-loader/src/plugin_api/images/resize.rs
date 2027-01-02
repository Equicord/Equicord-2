use image::{Rgba, RgbaImage, imageops};

// Triangle weights at destination pixel centers. Widen the filter when
// shrinking and normalize at the edges, as in imageops::resize.
fn triangles(source: u32, target: u32) -> impl Iterator<Item = Vec<(u32, f64)>> {
    let ratio = f64::from(source) / f64::from(target);
    let radius = ratio.max(1.);
    (0..target).map(move |out| {
        let center = (f64::from(out) + 0.5) * ratio;
        let first = (center - radius).floor() as u32;
        let end = ((center + radius).ceil() as u32).min(source);
        let mut taps = Vec::with_capacity((end - first) as usize);
        let mut total = 0.;
        for i in first..end {
            let weight = radius - (f64::from(i) + 0.5 - center).abs();
            if weight > 0. {
                taps.push((i, weight));
                total += weight;
            }
        }
        for (_, weight) in &mut taps {
            *weight /= total;
        }
        taps
    })
}

pub(super) fn smooth(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    if image.pixels().all(|pixel| pixel[3] == 255) {
        return imageops::resize(image, width, height, imageops::FilterType::Triangle);
    }

    // imageops assumes premultiplied input. Keep one line in high precision
    // so faint colors survive both passes without allocating a float frame.
    // Choose the smaller intermediate area for long, thin layers.
    let transpose = image.width() * height > image.height() * width;
    let axes = |x, y| if transpose { (y, x) } else { (x, y) };
    let (sw, sh) = axes(image.width(), image.height());
    let (w, h) = axes(width, height);
    let columns = triangles(sw, w).collect::<Vec<_>>();
    let mut line = vec![[0.; 4]; sw as usize];
    let mut output = RgbaImage::new(width, height);
    for (y, rows) in triangles(sh, h).enumerate() {
        line.fill([0.; 4]);
        for (row, weight) in rows {
            for (x, pixel) in line.iter_mut().enumerate() {
                let [r, g, b, a] = image[axes(x as u32, row)].0;
                let alpha = weight * f64::from(a);
                pixel[0] += alpha * f64::from(r);
                pixel[1] += alpha * f64::from(g);
                pixel[2] += alpha * f64::from(b);
                pixel[3] += alpha;
            }
        }
        for (x, taps) in columns.iter().enumerate() {
            let mut sum = [0.; 4];
            for &(column, weight) in taps {
                for (component, value) in sum.iter_mut().zip(line[column as usize]) {
                    *component += value * weight;
                }
            }
            let [r, g, b, a] = sum;
            if a >= 0.5 {
                let [r, g, b] = [r, g, b].map(|value| (value / a).round() as u8);
                output[axes(x as u32, y as u32)] = Rgba([r, g, b, a.round() as u8]);
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_rgb_never_tints_a_scaled_layer() {
        let mut strip = RgbaImage::from_pixel(2, 1, Rgba([0, 0, 255, 0]));
        for alpha in [1, 64, 255] {
            strip[(0, 0)] = Rgba([47, 91, 204, alpha]);
            let edge = Rgba([47, 91, 204, alpha.div_ceil(2)]);
            assert_eq!(smooth(&strip, 3, 1)[(1, 0)], edge);
            assert_eq!(smooth(&strip, 1, 3)[(0, 1)], edge);
            assert_eq!(smooth(&imageops::rotate90(&strip), 3, 1)[(1, 0)], edge);
            assert_eq!(smooth(&strip, 3, 1)[(2, 0)], Rgba([0; 4]));
        }
    }

    #[test]
    fn mixed_coverage_is_weighted_once_across_both_axes() {
        let mut image = RgbaImage::from_pixel(2, 2, Rgba([0, 255, 0, 0]));
        image[(0, 0)] = Rgba([255, 0, 0, 64]);
        image[(1, 1)] = Rgba([0, 0, 255, 192]);
        let center = Rgba([64, 0, 191, 64]);
        assert_eq!(smooth(&image, 1, 1)[(0, 0)], center);
        assert_eq!(smooth(&image, 3, 3)[(1, 1)], center);
    }

    #[test]
    fn opaque_layers_keep_the_native_triangle_filter() {
        let image = RgbaImage::from_fn(17, 11, |x, y| Rgba([x as u8, y as u8, 123, 255]));
        assert_eq!(
            smooth(&image, 7, 19),
            imageops::resize(&image, 7, 19, imageops::FilterType::Triangle)
        );
    }
}
