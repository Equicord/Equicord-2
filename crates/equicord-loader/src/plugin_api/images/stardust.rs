use super::{FRAMES, Frame, Job, Layer, Output, PIXELS, RgbaImage, Slot, font, gif_delay, size};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

pub(super) const BYTES: usize = 5 << 20;

fn number(value: &Value) -> Result<u32, &'static str> {
    value
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .ok_or("Invalid image parameter.")
}

fn bytes(value: &Value) -> Result<Vec<u8>, &'static str> {
    let data = value.as_str().ok_or("Missing image buffer.")?;
    if data.is_empty() || data.len() > BYTES.div_ceil(3) * 4 {
        return Err("Invalid image buffer length.");
    }
    let decoded = STANDARD.decode(data).map_err(|_| "Invalid image data.")?;
    if decoded.len() > BYTES {
        return Err("Image exceeds the worker limit.");
    }
    Ok(decoded)
}

fn rgba(source: &Value) -> Result<RgbaImage, &'static str> {
    let w = number(&source["width"])?;
    let h = number(&source["height"])?;
    let len = size(w, h)? * 4;
    let data = bytes(&source["data"])?;
    if data.len() != len {
        return Err("Expected RGBA pixels.");
    }
    RgbaImage::from_raw(w, h, data).ok_or("Expected RGBA pixels.")
}

pub(crate) fn prepare(op: &str, items: &[Value], width: u32, height: u32) -> Result<(Slot, Job), String> {
    let slot = Slot::acquire()?;
    let job = match (op, items) {
        ("icon", [Value::String(path), color, Value::String(format)]) => {
            Job::Icon(path.clone(), number(color)?, format.clone())
        }
        ("video", [data]) => Job::Video(bytes(data)?, width, height),
        ("thumbnail", [data]) => Job::Thumbnail(bytes(data)?, width),
        ("decode", [data]) => Job::Decode(bytes(data)?),
        ("toGif", [data]) => {
            size(width, height)?;
            Job::ToGif(bytes(data)?, width, height)
        }
        ("paint", strokes) => Job::Paint(super::paint::Drawing::read(strokes, width, height)?),
        ("text", [options]) => {
            size(width, 1)?;
            let text = options["text"].as_str().ok_or("Missing text.")?;
            let px = options["size"].as_f64().ok_or("Missing font size.")? as f32;
            let padding = number(&options["padding"])?;
            if text.is_empty()
                || text.len() > 2048
                || !(1.0..=128.0).contains(&px)
                || padding > 128
                || padding * 2 >= width
            {
                return Err("Invalid text length, font size or padding.".into());
            }
            let font_data = options
                .get("fontData")
                .filter(|value| !value.is_null())
                .map(bytes)
                .transpose()?;
            if font_data
                .as_ref()
                .is_some_and(|data| data.is_empty() || data.len() > 4 << 20)
            {
                return Err("Invalid font buffer length.".into());
            }
            Job::Text {
                text: text.to_owned(),
                font_data,
                italic: options["italic"] == true,
                width,
                font: match &options["font"] {
                    Value::String(name) => font::Source::system(name)?,
                    Value::Array(files) if (1..=font::COUNT).contains(&files.len()) => {
                        let mut remaining = font::BYTES;
                        let mut faces = Vec::with_capacity(files.len());
                        for file in files {
                            if file.as_str().is_none_or(|s| s.len() > remaining.div_ceil(3) * 4) {
                                return Err("Invalid font data or size.".into());
                            }
                            let data = bytes(file)?;
                            remaining = remaining.checked_sub(data.len()).ok_or("Font data exceeds 4 MiB.")?;
                            faces.push(data);
                        }
                        font::Source::Supplied(faces)
                    }
                    _ => return Err("Expected a font name or one or two fonts.".into()),
                },
                px,
                padding,
                color: number(&options["color"])?,
                background: number(&options["background"])?,
            }
        }
        ("png", [item]) => Job::Png(rgba(item)?),
        ("gif", items) if (1..=FRAMES).contains(&items.len()) => {
            if size(width, height)? * items.len() * 4 > BYTES {
                return Err("GIF exceeds the worker limit.".into());
            }
            let mut frames = Vec::new();
            for item in items {
                let image = rgba(item)?;
                let delay = gif_delay(number(&item["delay"])?)?;
                if image.dimensions() != (width, height) {
                    return Err("GIF frame sizes must match.".into());
                }
                frames.push(Frame::from_parts(image, 0, 0, delay));
            }
            Job::Gif(frames)
        }
        ("canvas", items) if items.len() <= FRAMES => {
            if size(width, height)? * 4 > BYTES {
                return Err("Canvas exceeds the worker limit.".into());
            }
            let mut layers = Vec::new();
            let mut drawn = 0;
            let mut input = 0;
            for item in items {
                let image = rgba(&item["image"])?;
                input += image.as_raw().len();
                if input > BYTES {
                    return Err("Layers exceed the worker limit.".into());
                }
                let width = number(&item["width"])?;
                let height = number(&item["height"])?;
                drawn += size(width, height)?;
                if drawn > PIXELS {
                    return Err("Too many canvas pixels.".into());
                }
                let rotate = match &item["rotate"] {
                    Value::Null => 0.,
                    value => value.as_f64().ok_or("Expected a rotation in degrees.")?,
                };
                let coord = |key: &str| {
                    item[key]
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .ok_or("Invalid image position.")
                };
                layers.push(Layer {
                    image,
                    x: coord("x")?,
                    y: coord("y")?,
                    width,
                    height,
                    rotate,
                    flip_x: item["flipX"].as_bool().unwrap_or(false),
                    smooth: item["smooth"].as_bool().unwrap_or(false),
                    flip_y: item["flipY"].as_bool().unwrap_or(false),
                });
            }
            Job::Canvas(width, height, layers)
        }
        _ => return Err("Invalid image operation or frame count.".into()),
    };
    Ok((slot, job))
}

pub(crate) fn encode(output: Output) -> Result<Value, String> {
    match output {
        Output::Bytes(data) if data.len() <= BYTES => Ok(Value::String(STANDARD.encode(data))),
        Output::Frames(frames) if frames.iter().map(|f| f.buffer().as_raw().len()).sum::<usize>() <= BYTES => {
            Ok(Value::Array(frames.into_iter().map(|f| {
                let (ms, divisor) = f.delay().numer_denom_ms();
                let image = f.into_buffer();
                json!({"width":image.width(),"height":image.height(),"delay":ms / divisor,"data":STANDARD.encode(image.into_raw())})
            }).collect()))
        }
        _ => Err("Image exceeds the worker limit.".into()),
    }
}

#[cfg(test)]
pub(crate) fn run(args: &[Value]) -> Result<Value, String> {
    let [Value::String(op), Value::Array(items), width, height] = args else {
        return Err("Invalid image request.".into());
    };
    let (_slot, job) = prepare(op, items, number(width)?, number(height)?)?;
    encode(job.run().map_err(|e| e.to_string())?)
}

#[test]
fn a_canvas_layer_without_rotation_keeps_its_pixels() {
    let image = json!({"width":1,"height":1,"data":"/wAA/w==","delay":0});
    let request = json!(["canvas", [{"image":image,"width":1,"height":1,"x":0,"y":0}],1,1]);
    assert_eq!(run(request.as_array().unwrap()).unwrap(), json!([image]));
    let request = json!(["canvas", [{"image":image,"width":1,"height":1,"x":0,"y":0,"rotate":-22.5}],1,1]);
    assert_eq!(run(request.as_array().unwrap()).unwrap(), json!([image]));
}

#[test]
fn image_worker_rejects_malformed_inputs() {
    let pixel = json!({"width":1,"height":1,"data":"AAAAAA==","delay":0});
    for request in [
        json!(["png", [{"width":1,"height":1,"data":"AA=="}],0,0]),
        json!(["toGif", ["AA=="], 0, 1]),
        json!(["toGif", ["AA=="], 1, 4097]),
        json!(["canvas", [], 4096, 4096]),
        json!(["icon", ["not-an-icon", 0xff003380_u32, "svg"], 0, 0]),
        json!(["gif", [pixel], 2, 1]),
        json!(["gif", vec![&pixel; FRAMES + 1], 1, 1]),
        json!(["canvas", [{"image":pixel,"width":1,"height":1,"x":0,"y":0,"rotate":"45"}],1,1]),
    ] {
        assert!(run(request.as_array().unwrap()).is_err());
    }
}
