//! An isolated brush layer. Each path contributes its opacity once, even at joins.

use image::{Pixel, Rgba, RgbaImage};

use super::{FRAMES, PIXELS, size};

type Point = [f64; 2];

struct Stroke {
    points: Vec<Point>,
    radius: f64,
    ink: Option<[u8; 4]>,
}

pub struct Drawing {
    width: u32,
    height: u32,
    remaining: usize,
    strokes: Vec<Stroke>,
}

impl Drawing {
    fn new(width: u32, height: u32, count: usize) -> Result<Self, &'static str> {
        size(width, height)?;
        #[cfg(not(feature = "quickjs"))]
        if width as usize * height as usize * 4 > super::stardust::BYTES {
            return Err("Brush layer exceeds the worker limit.");
        }
        if count > FRAMES {
            return Err("Expected up to 120 strokes.");
        }
        Ok(Self {
            width,
            height,
            remaining: 8192,
            strokes: Vec::with_capacity(count),
        })
    }

    fn points(&mut self, count: usize) -> Result<Vec<Point>, &'static str> {
        if !(1..=2048).contains(&count) {
            return Err("Expected 1 to 2048 points per stroke.");
        }
        self.remaining = self.remaining.checked_sub(count).ok_or("Too many brush points.")?;
        Ok(Vec::with_capacity(count.max(2)))
    }

    fn add(&mut self, width: f64, erase: bool, color: Option<f64>, mut points: Vec<Point>) -> Result<(), &'static str> {
        if !(1.0..=500.0).contains(&width) || points.iter().flatten().any(|p| !(-8192.0..=8192.0).contains(p)) {
            return Err("Invalid stroke width or coordinates.");
        }
        let ink = match (erase, color) {
            (true, None) => None,
            (false, Some(c)) if (0.0..=f64::from(u32::MAX)).contains(&c) && c.fract() == 0.0 => {
                Some((c as u32).to_be_bytes())
            }
            _ => return Err("Expected either an RGBA stroke color or an eraser."),
        };
        if points.len() == 1 {
            points.push(points[0]);
        }
        self.strokes.push(Stroke {
            points,
            radius: width / 2.0,
            ink,
        });
        Ok(())
    }

    #[cfg(feature = "quickjs")]
    pub(super) fn read<'js>(
        ctx: &rquickjs::Ctx<'js>,
        items: rquickjs::Array<'js>,
        width: u32,
        height: u32,
    ) -> rquickjs::Result<Self> {
        use rquickjs::{Array, Exception, Object};
        let invalid = |message: &str| Exception::throw_range(ctx, message);
        let mut layer = Self::new(width, height, items.len()).map_err(invalid)?;
        for i in 0..items.len() {
            let item: Object = items.get(i)?;
            let path: Array = item.get("points")?;
            let mut points = layer.points(path.len()).map_err(invalid)?;
            for j in 0..path.len() {
                let point: Object = path.get(j)?;
                points.push([point.get("x")?, point.get("y")?]);
            }
            let erase = item.get::<_, Option<bool>>("erase")?.unwrap_or_default();
            layer
                .add(item.get("width")?, erase, item.get("color")?, points)
                .map_err(invalid)?;
        }
        Ok(layer)
    }

    #[cfg(not(feature = "quickjs"))]
    pub(super) fn read(items: &[serde_json::Value], width: u32, height: u32) -> Result<Self, &'static str> {
        use serde_json::Value;
        let number = |value: &Value| value.as_f64().ok_or("Invalid stroke parameter.");
        let mut layer = Self::new(width, height, items.len())?;
        for item in items {
            let path = item["points"].as_array().ok_or("Missing stroke points.")?;
            let mut points = layer.points(path.len())?;
            for point in path {
                points.push([number(&point["x"])?, number(&point["y"])?]);
            }
            let erase = match item.get("erase") {
                None | Some(Value::Null) => false,
                Some(v) => v.as_bool().ok_or("Invalid eraser flag.")?,
            };
            let color = (!item["color"].is_null()).then(|| number(&item["color"])).transpose()?;
            layer.add(number(&item["width"])?, erase, color, points)?;
        }
        Ok(layer)
    }

    fn bounds(&self, points: &[Point], radius: f64) -> Bounds {
        let mut area = Bounds {
            left: self.width,
            top: self.height,
            right: 0,
            bottom: 0,
        };
        for &[x, y] in points {
            area.left = area.left.min((x - radius).floor() as u32);
            area.top = area.top.min((y - radius).floor() as u32);
            area.right = area.right.max((x + radius).ceil() as u32).min(self.width);
            area.bottom = area.bottom.max((y + radius).ceil() as u32).min(self.height);
        }
        area
    }

    pub(super) fn render(self) -> Result<RgbaImage, &'static str> {
        // Charge the clipped mask and every segment before allocating either output.
        let mut budget = PIXELS * 2;
        for Stroke { points, radius, .. } in &self.strokes {
            for path in std::iter::once(points.as_slice()).chain(points.windows(2)) {
                budget = budget
                    .checked_sub(self.bounds(path, *radius).area())
                    .ok_or("Too many brush pixels.")?;
            }
        }
        let mut image = RgbaImage::new(self.width, self.height);
        let mut coverage = Vec::new();
        for stroke in &self.strokes {
            let bounds = self.bounds(&stroke.points, stroke.radius);
            if bounds.area() == 0 {
                continue;
            }
            coverage.clear();
            coverage.resize(bounds.area(), 0_u8);
            for pair in stroke.points.windows(2) {
                let region = self.bounds(pair, stroke.radius);
                if region.area() == 0 {
                    continue;
                }
                let [x0, y0] = pair[0];
                let dx = pair[1][0] - x0;
                let dy = pair[1][1] - y0;
                let length = dx * dx + dy * dy;
                for y in region.top..region.bottom {
                    for x in region.left..region.right {
                        let u = f64::from(x) + 0.5 - x0;
                        let v = f64::from(y) + 0.5 - y0;
                        let t = if length > 0.0 {
                            ((u * dx + v * dy) / length).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let distance = ((u - t * dx).powi(2) + (v - t * dy).powi(2)).sqrt();
                        let alpha = ((stroke.radius + 0.5 - distance) * 255.0).round() as u8;
                        let pixel = &mut coverage[bounds.index(x, y)];
                        *pixel = (*pixel).max(alpha);
                    }
                }
            }
            for y in bounds.top..bounds.bottom {
                for x in bounds.left..bounds.right {
                    let alpha = coverage[bounds.index(x, y)];
                    if alpha == 0 {
                        continue;
                    }
                    let pixel = &mut image[(x, y)];
                    if let Some(mut ink) = stroke.ink {
                        ink[3] = multiply(ink[3], alpha);
                        pixel.blend(&Rgba(ink));
                    } else {
                        pixel[3] = multiply(pixel[3], 255 - alpha);
                        if pixel[3] == 0 {
                            *pixel = Rgba([0; 4]);
                        }
                    }
                }
            }
        }
        Ok(image)
    }
}

fn multiply(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 127) / 255) as u8
}

struct Bounds {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl Bounds {
    fn area(&self) -> usize {
        ((self.right - self.left) * (self.bottom - self.top)) as usize
    }

    fn index(&self, x: u32, y: u32) -> usize {
        ((y - self.top) * (self.right - self.left) + (x - self.left)) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Job, Layer, Output};
    use super::*;

    #[test]
    fn image_paint_round_caps_and_retraced_joins_share_one_opacity() {
        let mut layer = Drawing::new(8, 7, 1).unwrap();
        layer
            .add(
                4.,
                false,
                Some(0xff000080_u32.into()),
                vec![[2.5, 3.5], [5.5, 3.5], [2.5, 3.5]],
            )
            .unwrap();
        let image = layer.render().unwrap();
        assert_eq!(image[(3, 3)], Rgba([255, 0, 0, 128]));
        assert_eq!(image[(5, 3)], image[(3, 3)]);
        assert_eq!(image[(0, 3)], Rgba([255, 0, 0, 64]));
        assert_eq!(image[(7, 3)], image[(0, 3)]);
        assert_eq!(image[(0, 1)], Rgba([0; 4]));
        assert_eq!(image[(7, 5)], Rgba([0; 4]));
    }

    #[test]
    fn image_paint_clips_outside_paths_and_erases_only_the_brush_layer_before_crop() {
        let mut drawing = Drawing::new(5, 3, 3).unwrap();
        drawing
            .add(3., false, Some(0x00ff00ff_u32.into()), vec![[-2., 1.5], [7., 1.5]])
            .unwrap();
        drawing.add(2., true, None, vec![[2.5, 1.5]]).unwrap();
        drawing
            .add(3., false, Some(0xff0000ff_u32.into()), vec![[50., 50.]])
            .unwrap();
        let brush = drawing.render().unwrap();
        assert_eq!(brush[(0, 1)], Rgba([0, 255, 0, 255]));
        assert_eq!(brush[(1, 1)], Rgba([0, 255, 0, 127]));
        assert_eq!(brush[(2, 1)], Rgba([0; 4]));
        assert_eq!(brush[(4, 1)], brush[(0, 1)]);

        let source = RgbaImage::from_fn(5, 3, |x, y| Rgba([x as u8, y as u8, 255, 255]));
        let crop = |image| Layer {
            image,
            x: -2,
            y: -1,
            width: 5,
            height: 3,
            rotate: 0.,
            flip_x: false,
            flip_y: false,
            smooth: false,
        };
        let Output::Frames(frames) = Job::Canvas(3, 1, vec![crop(source), crop(brush)]).run().unwrap() else {
            panic!()
        };
        let result = frames[0].buffer();
        assert_eq!(result.dimensions(), (3, 1));
        assert_eq!(result[(0, 0)], Rgba([2, 1, 255, 255]));
        assert_eq!(result[(2, 0)], Rgba([0, 255, 0, 255]));
    }

    #[test]
    fn image_paint_rejects_unbounded_work_and_invalid_tools_before_rendering() {
        assert!(Drawing::new(5, 3, FRAMES + 1).is_err());
        assert!(Drawing::new(4097, 3, 1).is_err());
        let mut drawing = Drawing::new(500, 500, 1).unwrap();
        assert!(drawing.points(0).is_err());
        assert!(drawing.points(2049).is_err());
        for _ in 0..4 {
            assert!(drawing.points(2048).is_ok());
        }
        assert!(drawing.points(1).is_err());
        for (width, erase, color, x) in [
            (0., true, None, 0.),
            (501., true, None, 0.),
            (1., true, None, f64::NAN),
            (1., true, None, f64::INFINITY),
            (1., true, None, 8193.),
            (1., false, None, 0.),
            (1., true, Some(0.), 0.),
            (1., false, Some(0.5), 0.),
            (1., false, Some(-1.), 0.),
        ] {
            assert!(drawing.add(width, erase, color, vec![[x, 0.]]).is_err());
        }
        drawing.add(500., true, None, vec![[250., 250.]; 140]).unwrap();
        assert!(drawing.render().is_err());
        let empty = Drawing::new(2, 1, 0).unwrap().render().unwrap();
        assert_eq!(empty.as_raw(), &[0; 8]);
    }

    #[cfg(not(feature = "quickjs"))]
    #[test]
    fn image_paint_stardust_reads_points_and_rejects_bad_coordinates() {
        use super::super::stardust::run;
        use serde_json::json;

        let stroke = json!({"width":1,"color":0xff0000ff_u32,"points":[{"x":0.5,"y":0.5}]});
        let mut request = json!(["paint", [stroke], 1, 1]);
        assert_eq!(run(request.as_array().unwrap()).unwrap()[0]["data"], "/wAA/w==");
        request[1][0]["points"][0]["x"] = json!("0.5");
        assert!(run(request.as_array().unwrap()).is_err());
    }
}
