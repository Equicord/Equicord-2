use image::{Rgba, RgbaImage};

// Inverse-map destination pixel centers. A long, thin image can have a
// very large rotated bounding box, so allocate only the budgeted layer.
pub(super) fn fit(image: &RgbaImage, width: u32, height: u32, degrees: f64, smooth: bool) -> RgbaImage {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let w = f64::from(image.width());
    let h = f64::from(image.height());
    let dx = (w * cos.abs() + h * sin.abs()) / f64::from(width);
    let dy = (w * sin.abs() + h * cos.abs()) / f64::from(height);
    RgbaImage::from_fn(width, height, |x, y| {
        let x = (f64::from(x) + 0.5 - f64::from(width) / 2.) * dx;
        let y = (f64::from(y) + 0.5 - f64::from(height) / 2.) * dy;
        let u = x * cos + y * sin + w / 2.;
        let v = y * cos - x * sin + h / 2.;
        if smooth {
            return bilinear(image, u - 0.5, v - 0.5);
        }
        if u < 0. || v < 0. || u >= w || v >= h {
            return Rgba([0; 4]);
        }
        *image.get_pixel(u as u32, v as u32)
    })
}

// Interpolate premultiplied colors so hidden RGB does not tint text edges.
fn bilinear(image: &RgbaImage, x: f64, y: f64) -> Rgba<u8> {
    let left = x.floor() as i32;
    let top = y.floor() as i32;
    let dx = x - f64::from(left);
    let dy = y - f64::from(top);
    let mut rgb = [0.; 3];
    let mut alpha = 0.;
    for (py, wy) in [(top, 1. - dy), (top + 1, dy)] {
        for (px, wx) in [(left, 1. - dx), (left + 1, dx)] {
            let Some(pixel) = image.get_pixel_checked(px as u32, py as u32) else {
                continue;
            };
            let weight = wx * wy * f64::from(pixel[3]);
            alpha += weight;
            for (sum, value) in rgb.iter_mut().zip(pixel.0) {
                *sum += weight * f64::from(value);
            }
        }
    }
    if alpha < 0.5 {
        return Rgba([0; 4]);
    }
    let [r, g, b] = rgb.map(|sum| (sum / alpha).round() as u8);
    Rgba([r, g, b, alpha.round() as u8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_rotation_maps_clockwise_and_keeps_corners_transparent() {
        let strip = RgbaImage::from_fn(3, 1, |x, _| Rgba([x as u8, 0, 0, 255]));
        let result = fit(&strip, 3, 3, 45., false);
        assert_eq!(result[(0, 2)], Rgba([0; 4]));
        assert_eq!(result[(2, 0)], Rgba([0; 4]));
        for i in 0..3 {
            assert_eq!(result[(i, i)], strip[(i, 0)]);
        }
    }

    #[test]
    fn image_rotation_blends_coverage_without_transparent_color_bleed() {
        let mut strip = RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 0]));
        strip[(0, 0)] = Rgba([0, 255, 0, 255]);
        assert_eq!(fit(&strip, 1, 1, 31.5, true)[(0, 0)], Rgba([0, 255, 0, 128]));
        assert_eq!(bilinear(&strip, -0.5, 0.), Rgba([0, 255, 0, 128]));
    }
}
