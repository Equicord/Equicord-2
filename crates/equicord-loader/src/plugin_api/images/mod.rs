use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicUsize, Ordering};

use ab_glyph::{ScaleFont, point};
use image::Delay;
use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, Pixel, Rgba, RgbaImage,
    imageops,
};
#[cfg(feature = "quickjs")]
use rquickjs::{Array, Ctx, Exception, Object, TypedArray};

mod font;
mod paint;
mod resize;
mod rotation;
#[cfg(not(feature = "quickjs"))]
pub(crate) mod stardust;
mod transcode;
#[cfg(windows)]
mod woff2;

const PIXELS: usize = 4096 * 4096;
const FRAMES: usize = 120;
#[cfg(feature = "quickjs")]
const ENCODED_BYTES: usize = 8 << 20;
#[cfg(not(feature = "quickjs"))]
const ENCODED_BYTES: usize = stardust::BYTES;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub struct Slot;

impl Slot {
    fn acquire() -> Result<Self, &'static str> {
        ACTIVE
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 2).then_some(n + 1))
            .map_err(|_| "Two image jobs are already running.")?;
        Ok(Self)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub enum Output {
    Frames(Vec<Frame>),
    Bytes(Vec<u8>),
}

pub struct Layer {
    image: RgbaImage,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    rotate: f64,
    flip_x: bool,
    flip_y: bool,
    smooth: bool,
}

pub enum Job {
    Icon(String, u32, String),
    Video(Vec<u8>, u32, u32),
    Thumbnail(Vec<u8>, u32),
    Decode(Vec<u8>),
    ToGif(Vec<u8>, u32, u32),
    Canvas(u32, u32, Vec<Layer>),
    Paint(paint::Drawing),
    Text {
        text: String,
        width: u32,
        font: font::Source,
        px: f32,
        padding: u32,
        color: u32,
        background: u32,
    },
    Gif(Vec<Frame>),
    Png(RgbaImage),
}

fn size(width: u32, height: u32) -> Result<usize, &'static str> {
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
        return Err("Image dimensions must be between 1 and 4096 pixels.");
    }
    Ok(width as usize * height as usize)
}

fn gif_delay(ms: u32) -> Result<Delay, &'static str> {
    if ms > 655350 {
        return Err("GIF delay exceeds 655350 ms.");
    }
    Ok(Delay::from_numer_denom_ms((ms + 5) / 10 * 10, 1))
}

fn animation((w, h): (u32, u32), frames: image::Frames<'_>) -> Result<Output, Box<dyn std::error::Error>> {
    // Decoders composite subframes onto the whole canvas. Budget that canvas for every frame.
    let pixels = size(w, h)?;
    let max = FRAMES.min(PIXELS / pixels);
    #[cfg(not(feature = "quickjs"))]
    let max = max.min(stardust::BYTES / 4 / pixels);
    if max == 0 {
        return Err("Animation exceeds the worker limit.".into());
    }
    let mut output = Vec::new();
    for frame in frames {
        if output.len() == max {
            return Err("Animation exceeds the frame or pixel limit.".into());
        }
        output.push(frame?);
    }
    if output.is_empty() {
        return Err("Animation has no frames.".into());
    }
    Ok(Output::Frames(output))
}

fn still(mut decoder: impl ImageDecoder, mut limits: Limits) -> image::ImageResult<DynamicImage> {
    // Match ImageReader::decode's allocation check when reusing a decoder after the animation probe.
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    DynamicImage::from_decoder(decoder)
}

// Both consumers receive complete canvases from the codec, including APNG
// blend and disposal. Only decode exports all of those canvases to JS.
fn decode(
    data: Vec<u8>,
    output: impl FnOnce((u32, u32), image::Frames<'_>) -> Result<Output, Box<dyn std::error::Error>>,
) -> Result<Output, Box<dyn std::error::Error>> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 << 20);
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let image = match reader.format() {
        Some(ImageFormat::Gif) => {
            let mut decoder = GifDecoder::new(reader.into_inner())?;
            decoder.set_limits(limits)?;
            return output(decoder.dimensions(), decoder.into_frames());
        }
        Some(ImageFormat::Png) => {
            let decoder = PngDecoder::with_limits(reader.into_inner(), limits.clone())?;
            if decoder.is_apng()? {
                return output(decoder.dimensions(), decoder.apng()?.into_frames());
            }
            still(decoder, limits)?
        }
        Some(ImageFormat::WebP) => {
            let mut decoder = WebPDecoder::new(reader.into_inner())?;
            if decoder.has_animation() {
                decoder.set_limits(limits)?;
                return output(decoder.dimensions(), decoder.into_frames());
            }
            still(decoder, limits)?
        }
        _ => {
            reader.limits(limits);
            reader.decode()?
        }
    }
    .into_rgba8();
    let dimensions = image.dimensions();
    let frame = std::iter::once(Ok(Frame::new(image)));
    output(dimensions, image::Frames::new(Box::new(frame)))
}

#[cfg(feature = "quickjs")]
fn copy(ctx: &Ctx<'_>, bytes: TypedArray<'_, u8>, limit: usize) -> rquickjs::Result<Vec<u8>> {
    // SAFETY: copy the buffer before calling back into QuickJS.
    let data = unsafe { bytes.as_bytes() }.unwrap_or_default();
    if data.is_empty() || data.len() > limit {
        return Err(Exception::throw_range(ctx, "Invalid image buffer length."));
    }
    Ok(data.to_vec())
}

impl Job {
    #[cfg(feature = "quickjs")]
    pub fn read<'js>(
        ctx: &Ctx<'js>,
        op: &str,
        args: Array<'js>,
        width: u32,
        height: u32,
    ) -> rquickjs::Result<(Slot, Self)> {
        let invalid = |message: &str| Exception::throw_range(ctx, message);
        let slot = Slot::acquire().map_err(invalid)?;
        if op == "icon" {
            return Ok((slot, Self::Icon(args.get(0)?, args.get(1)?, args.get(2)?)));
        }
        if op == "decode" {
            return Ok((slot, Self::Decode(copy(ctx, args.get(0)?, ENCODED_BYTES)?)));
        }
        if op == "toGif" {
            size(width, height).map_err(invalid)?;
            let bytes = copy(ctx, args.get(0)?, ENCODED_BYTES)?;
            return Ok((slot, Self::ToGif(bytes, width, height)));
        }
        if op == "paint" {
            return Ok((slot, Self::Paint(paint::Drawing::read(ctx, args, width, height)?)));
        }
        if op == "video" {
            size(width, height).map_err(invalid)?;
            return Ok((slot, Self::Video(copy(ctx, args.get(0)?, 8 << 20)?, width, height)));
        }
        if op == "thumbnail" {
            return Ok((slot, Self::Thumbnail(copy(ctx, args.get(0)?, 8 << 20)?, width)));
        }
        if op == "text" {
            size(width, 1).map_err(invalid)?;
            let options: Object = args.get(0)?;
            let text: String = options.get("text")?;
            let px: f32 = options.get("size")?;
            let padding: u32 = options.get("padding")?;
            if text.is_empty()
                || text.len() > 2048
                || !(1.0..=128.0).contains(&px)
                || padding > 128
                || padding * 2 >= width
            {
                return Err(invalid("Invalid text length, font size or padding."));
            }
            let value: rquickjs::Value = options.get("font")?;
            let font = if let Some(files) = value.as_array() {
                if !(1..=font::COUNT).contains(&files.len()) {
                    return Err(invalid("Expected one or two fonts."));
                }
                let mut remaining = font::BYTES;
                let mut faces = Vec::with_capacity(files.len());
                for index in 0..files.len() {
                    let data = copy(ctx, files.get(index)?, remaining)?;
                    remaining -= data.len();
                    faces.push(data);
                }
                font::Source::Supplied(faces)
            } else {
                let name = value.as_string().ok_or_else(|| invalid("Expected a font family."))?;
                font::Source::system(&name.to_string()?).map_err(invalid)?
            };
            return Ok((
                slot,
                Self::Text {
                    text,
                    width,
                    font,
                    px,
                    padding,
                    color: options.get("color")?,
                    background: options.get("background")?,
                },
            ));
        }
        let count = args.len();
        if count > FRAMES || (op != "canvas" && count == 0) {
            return Err(invalid("Expected up to 120 frames."));
        }
        let mut pixels = 0;
        let mut drawn = 0;
        let mut layers = Vec::new();
        let mut frames = Vec::new();
        if op == "canvas" {
            size(width, height).map_err(invalid)?;
        }
        for i in 0..count {
            let item: Object = args.get(i)?;
            let source: Object = if op == "canvas" {
                item.get("image")?
            } else {
                item.clone()
            };
            let w = source.get("width")?;
            let h = source.get("height")?;
            let area = size(w, h).map_err(invalid)?;
            pixels += area;
            if pixels > PIXELS {
                return Err(invalid("Too many input pixels."));
            }
            let data = copy(ctx, source.get("data")?, area * 4)?;
            let image = RgbaImage::from_raw(w, h, data).ok_or_else(|| invalid("Expected RGBA pixels."))?;
            match op {
                "png" => return Ok((slot, Self::Png(image))),
                "gif" => {
                    if (w, h) != (width, height) {
                        return Err(invalid("GIF frame sizes must match."));
                    }
                    let delay = gif_delay(item.get("delay")?).map_err(invalid)?;
                    frames.push(Frame::from_parts(image, 0, 0, delay));
                }
                "canvas" => {
                    let dw = item.get("width")?;
                    let dh = item.get("height")?;
                    drawn += size(dw, dh).map_err(invalid)?;
                    if drawn > PIXELS {
                        return Err(invalid("Too many canvas pixels."));
                    }
                    let rotate = item.get::<_, Option<f64>>("rotate")?.unwrap_or_default();
                    if !rotate.is_finite() {
                        return Err(invalid("Expected a finite rotation in degrees."));
                    }
                    layers.push(Layer {
                        image,
                        x: item.get("x")?,
                        y: item.get("y")?,
                        width: dw,
                        height: dh,
                        rotate,
                        smooth: item.get::<_, Option<bool>>("smooth")?.unwrap_or_default(),
                        flip_x: item.get::<_, Option<bool>>("flipX")?.unwrap_or_default(),
                        flip_y: item.get::<_, Option<bool>>("flipY")?.unwrap_or_default(),
                    });
                }
                _ => return Err(invalid("Unknown image operation.")),
            }
        }
        Ok((
            slot,
            if op == "canvas" {
                Self::Canvas(width, height, layers)
            } else {
                Self::Gif(frames)
            },
        ))
    }

    #[cfg(test)]
    pub fn run(self) -> Result<Output, Box<dyn std::error::Error>> {
        self.run_while(|| true)
    }

    pub(crate) fn run_while(self, active: impl Fn() -> bool) -> Result<Output, Box<dyn std::error::Error>> {
        let mut bytes = Vec::new();
        match self {
            Self::Icon(path, color, format) => {
                bytes = crate::plugins::icon_viewer::encode(&path, color, &format)?;
            }
            Self::Thumbnail(data, side) => {
                if !(1..=512).contains(&side) {
                    return Err("Thumbnail size must be between 1 and 512 pixels.".into());
                }
                let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
                reader.limits(decode_limits());
                let mut image = reader.decode()?;
                if image.width().max(image.height()) > side {
                    image = image.thumbnail(side, side);
                }
                DynamicImage::ImageRgba8(image.into_rgba8())
                    .write_to(&mut Cursor::new(&mut bytes), ImageFormat::WebP)?;
            }
            Self::Video(data, max_width, max_height) => {
                use crate::utils::process::{run, temporary_file};
                use std::io::Write;
                use std::process::Command;

                size(max_width, max_height)?;
                let container = if data.get(4..8) == Some(b"ftyp") {
                    "mov"
                } else if data.starts_with(b"\x1a\x45\xdf\xa3") {
                    "matroska"
                } else {
                    return Err("Choose an MP4, MOV or WebM video.".into());
                };
                let ffmpeg = crate::utils::find_ffmpeg().ok_or("Add FFmpeg to PATH and restart Phoenix.")?;
                let probe = ffmpeg.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
                if !probe.is_file() {
                    return Err("Install FFprobe alongside FFmpeg.".into());
                }
                let mut input = temporary_file()?;
                input.write_all(&data)?;
                drop(data);
                let args = [
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "fd,pipe",
                    "-max_pixels",
                    "16777216",
                    "-threads",
                    "2",
                    "-f",
                    container,
                    "-i",
                    "fd:",
                ];
                let mut probe = Command::new(probe);
                probe.args(args).args([
                    "-select_streams",
                    "v:0",
                    "-show_entries",
                    "format=duration:stream=width,height,duration:stream_side_data=rotation",
                    "-of",
                    "json",
                ]);
                let info: serde_json::Value = serde_json::from_reader(
                    run(&mut probe, input.try_clone()?, 10)
                        .map_err(|_| "FFprobe could not read this video.")?
                        .take(65536),
                )?;
                let stream = &info["streams"][0];
                let duration = [&stream["duration"], &info["format"]["duration"]]
                    .into_iter()
                    .filter_map(|v| v.as_str()?.parse::<f64>().ok())
                    .find(|&s| s.is_finite() && s > 0.0)
                    .ok_or("Video duration is unavailable.")?;
                if duration > 600.0 {
                    return Err("Choose a video of ten minutes or less.".into());
                }
                let mut width = stream["width"].as_u64().unwrap_or_default() as u32;
                let mut height = stream["height"].as_u64().unwrap_or_default() as u32;
                let pixels = size(width, height)?;
                if stream["side_data_list"].as_array().is_some_and(|list| {
                    list.iter().any(|item| {
                        item["rotation"]
                            .as_i64()
                            .is_some_and(|angle| angle.rem_euclid(180) == 90)
                    })
                }) {
                    std::mem::swap(&mut width, &mut height);
                }
                let count = ((duration * 30.0).round() as usize).clamp(1, FRAMES);
                #[cfg(feature = "quickjs")]
                let budget = PIXELS;
                #[cfg(not(feature = "quickjs"))]
                let budget = stardust::BYTES / 4;
                let scale = 1.0_f64
                    .min(max_width as f64 / width as f64)
                    .min(max_height as f64 / height as f64)
                    .min((budget as f64 / (count * pixels) as f64).sqrt());
                let w = ((width as f64 * scale) as u32).max(1);
                let h = ((height as f64 * scale) as u32).max(1);
                let frame_bytes = size(w, h)? * 4;
                let mut decoder = Command::new(ffmpeg);
                let rate = count as f64 / duration;
                decoder.args(args).args([
                    "-map",
                    "0:v:0",
                    "-vf",
                    &format!("setpts=PTS-STARTPTS,fps={rate}:round=up,scale={w}:{h}"),
                    "-frames:v",
                    &count.to_string(),
                    "-threads",
                    "1",
                    "-pix_fmt",
                    "rgba",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ]);
                let mut output = run(&mut decoder, input, 30).map_err(|_| "FFmpeg could not decode this video.")?;
                let len = output.metadata()?.len() as usize;
                if len == 0 || len > frame_bytes * count || !len.is_multiple_of(frame_bytes) {
                    return Err("The video has no complete frames.".into());
                }
                let count = len / frame_bytes;
                let mut frames = Vec::with_capacity(count);
                let mut elapsed = 0;
                for i in 1..=count {
                    let mut image = RgbaImage::new(w, h);
                    output.read_exact(&mut image)?;
                    let end = (duration * 100.0 * i as f64 / count as f64).round() as u32;
                    let delay = image::Delay::from_numer_denom_ms((end - elapsed).max(1) * 10, 1);
                    frames.push(Frame::from_parts(image, 0, 0, delay));
                    elapsed = end;
                }
                return Ok(Output::Frames(frames));
            }
            Self::Decode(data) => return decode(data, animation),
            Self::ToGif(data, width, height) => {
                return decode(data, |source, frames| {
                    transcode::gif(source, frames, (width, height), active)
                });
            }
            Self::Text {
                text,
                width,
                font,
                px,
                padding,
                color,
                background,
            } => {
                let fonts = font.load(px, &text)?;
                let (space, glyph) = font::glyph(&fonts, ' ');
                let spacing = fonts[space].h_advance(glyph.id);
                let available = (width - padding * 2) as f32;
                let mut lines = vec![];
                for paragraph in text.split('\n') {
                    let mut line = Vec::new();
                    let mut advance = 0.0;
                    for word in paragraph.split_whitespace() {
                        let mut glyphs = Vec::new();
                        let mut length = 0.0;
                        for c in word.chars() {
                            let (face, glyph) = font::glyph(&fonts, c);
                            length += fonts[face].h_advance(glyph.id);
                            glyphs.push((face, glyph));
                        }
                        if !line.is_empty() && advance + spacing + length > available {
                            lines.push((line, advance));
                            line = Vec::new();
                            advance = 0.0;
                        }
                        if !line.is_empty() {
                            advance += spacing;
                        }
                        for (face, mut glyph) in glyphs {
                            let glyph_width = fonts[face].h_advance(glyph.id);
                            if glyph_width > available {
                                return Err("Text is too wide. Increase the width or reduce the font size.".into());
                            }
                            if !line.is_empty() && advance + glyph_width > available {
                                lines.push((line, advance));
                                line = Vec::new();
                                advance = 0.0;
                            }
                            glyph.position.x = advance;
                            advance += glyph_width;
                            line.push((face, glyph));
                        }
                    }
                    lines.push((line, advance));
                }
                let step = px * 1.2;
                let height = (lines.len() as f32 * step).ceil() as u32 + padding * 2;
                size(width, height)?;
                #[cfg(not(feature = "quickjs"))]
                if width as usize * height as usize * 4 > stardust::BYTES {
                    return Err("Image exceeds the worker limit.".into());
                }
                let mut image = RgbaImage::from_pixel(width, height, Rgba(background.to_be_bytes()));
                let mut budget = PIXELS;
                for (i, (line, advance)) in lines.into_iter().enumerate() {
                    for (face, mut glyph) in line {
                        glyph.position += point(
                            (width as f32 - advance) / 2.0,
                            padding as f32 + i as f32 * step + fonts[0].ascent(),
                        );
                        let Some(outline) = fonts[face].outline_glyph(glyph) else {
                            continue;
                        };
                        let bounds = outline.px_bounds();
                        if bounds.width() > 4096.0 || bounds.height() > 4096.0 {
                            return Err("Glyph exceeds the image dimensions.".into());
                        }
                        budget = budget
                            .checked_sub(bounds.width() as usize * bounds.height() as usize)
                            .ok_or("Too many text pixels.")?;
                        outline.draw(|x, y, coverage| {
                            let x = (bounds.min.x as i32 + x as i32) as u32;
                            let y = (bounds.min.y as i32 + y as i32) as u32;
                            if let Some(pixel) = image.get_pixel_mut_checked(x, y) {
                                let mut ink = color.to_be_bytes();
                                ink[3] = (ink[3] as f32 * coverage).round() as u8;
                                pixel.blend(&Rgba(ink));
                            }
                        });
                    }
                }
                return Ok(Output::Frames(vec![Frame::new(image)]));
            }
            Self::Paint(layer) => return Ok(Output::Frames(vec![Frame::new(layer.render()?)])),
            Self::Canvas(width, height, layers) => {
                let mut canvas = RgbaImage::new(width, height);
                for Layer {
                    mut image,
                    x,
                    y,
                    width: w,
                    height: h,
                    rotate,
                    flip_x,
                    flip_y,
                    smooth,
                } in layers
                {
                    if flip_x {
                        imageops::flip_horizontal_in_place(&mut image);
                    }
                    if flip_y {
                        imageops::flip_vertical_in_place(&mut image);
                    }
                    let image = match rotate.rem_euclid(360.) {
                        0. => image,
                        90. => imageops::rotate90(&image),
                        180. => imageops::rotate180(&image),
                        270. => imageops::rotate270(&image),
                        angle => rotation::fit(&image, w, h, angle, smooth),
                    };
                    let image = if image.dimensions() == (w, h) {
                        image
                    } else if smooth {
                        resize::smooth(&image, w, h)
                    } else {
                        RgbaImage::from_fn(w, h, |x, y| {
                            *image.get_pixel(
                                (2 * x + 1) * image.width() / (2 * w),
                                (2 * y + 1) * image.height() / (2 * h),
                            )
                        })
                    };
                    imageops::overlay(&mut canvas, &image, x.into(), y.into());
                }
                return Ok(Output::Frames(vec![Frame::new(canvas)]));
            }
            Self::Gif(frames) => {
                let mut encoder = GifEncoder::new_with_speed(&mut bytes, 20);
                encoder.set_repeat(Repeat::Infinite)?;
                encoder.encode_frames(frames)?;
            }
            Self::Png(image) => {
                DynamicImage::ImageRgba8(image).write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?
            }
        }
        Ok(Output::Bytes(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_images_decode_to_one_rgba_frame() {
        for format in [ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Png] {
            let mut bytes = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(2, 1).write_to(&mut bytes, format).unwrap();
            let Output::Frames(frames) = Job::Decode(bytes.into_inner()).run().unwrap() else {
                panic!()
            };
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].buffer().as_raw(), &[0, 0, 0, 255, 0, 0, 0, 255]);
        }
    }

    #[test]
    fn apng_and_animated_webp_preserve_frame_pixels_and_delays() {
        // Two lossless 1x1 frames, first red for 40 ms, then blue for 90 ms.
        for data in [
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACGFjVEwAAAACAAAAAPONk3AAAAAaZmNUTAAAAAAAAAAB\
             AAAAAQAAAAAAAAAAACgD6AAALn3WhQAAAA1JREFUeJxj+M/A8B8ABQAB/4mZPR0AAAAaZmNUTAAAAAEAAAABAAAAAQAA\
             AAAAAAAAAFoD6AAANhyP/gAAABFmZEFUAAAAAnicY2Bg+P8fAAMCAf/1e6XXAAAAAElFTkSuQmCC",
            "UklGRoQAAABXRUJQVlA4WAoAAAACAAAAAAAAAAAAQU5JTQYAAAAAAAAAAABBTk1GKAAAAAAAAAAAAAAAAAAAACgAAAJW\
             UDhMDwAAAC8AAAAABxD9j/4HIqL/AQBBTk1GKAAAAAAAAAAAAAAAAAAAAFoAAAJWUDhMDwAAAC8AAAAABxDR//4HIqL/AQA=",
        ] {
            let original = crate::bridge::b64_decode(data);
            let Output::Bytes(gif) = Job::ToGif(original.clone(), 1, 1).run().unwrap() else {
                panic!()
            };
            for bytes in [original, gif] {
                let Output::Frames(frames) = Job::Decode(bytes).run().unwrap() else {
                    panic!()
                };
                assert_eq!(frames.len(), 2);
                for (frame, (color, ms)) in frames.iter().zip([([255, 0, 0, 255], 40), ([0, 0, 255, 255], 90)]) {
                    assert_eq!(frame.buffer().as_raw(), &color);
                    let (numer, denom) = frame.delay().numer_denom_ms();
                    assert_eq!(numer, ms * denom);
                }
            }
        }
    }

    #[test]
    fn a_gif_with_an_oversized_logical_screen_is_refused() {
        let Output::Bytes(mut bytes) = Job::Gif(vec![Frame::new(RgbaImage::new(1, 1))]).run().unwrap() else {
            panic!()
        };
        bytes[6..8].copy_from_slice(&4097u16.to_le_bytes());
        assert!(Job::ToGif(bytes.clone(), 1, 1).run().is_err());
        assert!(Job::Decode(bytes).run().is_err());
    }

    #[test]
    fn a_gif_past_the_frame_limit_is_refused_instead_of_truncated() {
        let Output::Bytes(bytes) = Job::Gif(vec![Frame::new(RgbaImage::new(1, 1)); 121]).run().unwrap() else {
            panic!()
        };
        assert!(Job::ToGif(bytes.clone(), 1, 1).run().is_err());
        assert!(Job::Decode(bytes).run().is_err());
    }
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 << 20);
    limits
}
