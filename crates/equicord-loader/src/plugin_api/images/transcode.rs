use std::cell::Cell;
use std::io::{self, Write};

use image::{Frame, Frames, GenericImage, RgbaImage};

use super::{ENCODED_BYTES, FRAMES, GifEncoder, Output, PIXELS, Repeat, gif_delay, resize, size};

// GifEncoder finishes the stream from Drop. Consume writes after overflow,
// including that trailer, and reject the entire output before returning it.
struct Limited<'a> {
    bytes: &'a mut Vec<u8>,
    overflow: &'a Cell<bool>,
}

impl Write for Limited<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > ENCODED_BYTES - self.bytes.len() {
            self.overflow.set(true);
        } else if !self.overflow.get() {
            self.bytes.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Sticker canvases fit the longest constrained axis and start at (0, 0).
// Clamp the short axis to one pixel for very thin source images.
fn fit(image: RgbaImage, (width, height): (u32, u32)) -> image::ImageResult<RgbaImage> {
    let (w, h) = image.dimensions();
    let scaled = if w * height <= h * width {
        (((w * height + h / 2) / h).max(1), height)
    } else {
        (width, ((h * width + w / 2) / w).max(1))
    };
    let layer = if scaled == (w, h) {
        image
    } else {
        let resized = resize::smooth(&image, scaled.0, scaled.1);
        drop(image);
        resized
    };
    if scaled == (width, height) {
        return Ok(layer);
    }
    let mut canvas = RgbaImage::new(width, height);
    canvas.copy_from(&layer, 0, 0)?;
    Ok(canvas)
}

pub(super) fn gif(
    source: (u32, u32),
    mut frames: Frames<'_>,
    target: (u32, u32),
    active: impl Fn() -> bool,
) -> Result<Output, Box<dyn std::error::Error>> {
    let input = size(source.0, source.1)?;
    let output = size(target.0, target.1)?;
    let max = FRAMES.min(PIXELS / input.max(output));
    let mut bytes = Vec::new();
    let overflow = Cell::new(false);
    let writer = Limited {
        bytes: &mut bytes,
        overflow: &overflow,
    };
    let mut encoder = GifEncoder::new_with_speed(writer, 20);
    encoder.set_repeat(Repeat::Infinite)?;
    let mut count = 0;
    while !overflow.get() {
        if !active() {
            return Err("Image job cancelled.".into());
        }
        let Some(frame) = frames.next() else { break };
        if count == max {
            return Err("Animation exceeds the frame or pixel limit.".into());
        }
        let frame = frame?;
        if frame.buffer().dimensions() != source || frame.left() != 0 || frame.top() != 0 {
            return Err("Expected a composited animation frame.".into());
        }
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay = gif_delay(numer / denom)?;
        let canvas = fit(frame.into_buffer(), target)?;
        if !active() {
            return Err("Image job cancelled.".into());
        }
        // Consume this frame before asking the decoder for another.
        encoder.encode_frame(Frame::from_parts(canvas, 0, 0, delay))?;
        count += 1;
    }
    drop(encoder);
    if overflow.get() {
        return Err("Encoded GIF exceeds the worker limit.".into());
    }
    if count == 0 {
        return Err("Animation has no frames.".into());
    }
    Ok(Output::Bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_api::images::Job;
    use image::Rgba;

    fn gif_bytes(frames: Vec<Frame>) -> Vec<u8> {
        let Output::Bytes(bytes) = Job::Gif(frames).run().unwrap() else {
            panic!()
        };
        bytes
    }

    fn convert(bytes: Vec<u8>, width: u32, height: u32) -> Vec<Frame> {
        let Output::Bytes(gif) = Job::ToGif(bytes, width, height).run().unwrap() else {
            panic!()
        };
        let Output::Frames(frames) = Job::Decode(gif).run().unwrap() else {
            panic!()
        };
        frames
    }

    #[test]
    fn gif_disposes_the_prior_frame_and_pads_from_the_top_left() {
        let mut first = RgbaImage::new(2, 1);
        let mut second = first.clone();
        first[(0, 0)] = Rgba([255, 0, 0, 255]);
        second[(1, 0)] = Rgba([0, 0, 255, 255]);
        let frames = convert(gif_bytes(vec![Frame::new(first), Frame::new(second)]), 2, 4);
        assert_eq!(frames[0].buffer()[(0, 0)], Rgba([255, 0, 0, 255]));
        assert_eq!(frames[1].buffer()[(0, 0)][3], 0);
        assert_eq!(frames[1].buffer()[(1, 0)], Rgba([0, 0, 255, 255]));
        for frame in frames {
            assert!(frame.buffer().rows().skip(1).flatten().all(|pixel| pixel[3] == 0));
        }
        let portrait = RgbaImage::from_pixel(1, 9, Rgba([0, 255, 0, 255]));
        let image = fit(portrait, (5, 2)).unwrap();
        assert_eq!(image[(0, 1)], Rgba([0, 255, 0, 255]));
        assert_eq!(image[(1, 0)][3], 0);
    }

    #[test]
    fn cancellation_drops_the_current_canvas_before_decoding_more() {
        let produced = Cell::new(0);
        let frames = Frames::new(Box::new((0..FRAMES).map(|index| {
            produced.set(index + 1);
            Ok(Frame::new(RgbaImage::new(1, 1)))
        })));
        let result = gif((1, 1), frames, (1, 1), || produced.get() == 0);
        assert!(result.is_err());
        assert_eq!(produced.get(), 1);
    }

    #[test]
    fn gif_output_rejects_overflow_even_on_the_last_byte() {
        let overflow = Cell::new(false);
        let mut bytes = vec![0; ENCODED_BYTES - 1];
        let mut writer = Limited {
            bytes: &mut bytes,
            overflow: &overflow,
        };
        writer.write_all(&[1]).unwrap();
        assert!(!overflow.get());
        writer.write_all(&[2]).unwrap();
        assert!(overflow.get());
        assert_eq!(bytes.len(), ENCODED_BYTES);
    }
}
