//! GIF -> animated WebP, composing frames exactly like gif2webp does.
//!
//! The GIF is parsed by the memory-safe `gif` crate (palette indices only);
//! the frame blending and disposal below is a port of libwebp's
//! `examples/gifdec.c` (GIFReadFrame / GIFBlendFrames / GIFDisposeFrame /
//! GIFGetBackgroundColor) and of the main loop of `examples/gif2webp.c`.

use std::io::Cursor;
use std::num::NonZeroU64;

use gif::{ColorOutput, DecodeOptions, DisposalMethod, MemoryLimit, Repeat};

use crate::decode::{guarded, Limits};
use crate::error::{Error, Result};
use crate::webp::AnimEncoder;

const TRANSPARENT: u32 = 0x0000_0000;
const WHITE: u32 = 0xFFFF_FFFF;

/// Converts a GIF (animated or still) to WebP the way `gif2webp [-mt]` does:
/// lossless, kmin 9 / kmax 17, frames of <= 10 ms forced to 100 ms.
/// Only the ICC profile is kept (gif2webp keeps XMP by default; we never write XMP).
pub fn gif_to_webp(data: &[u8], limits: &Limits, multithread: bool) -> Result<Vec<u8>> {
    if data.is_empty() {
        return Err(Error::EmptyInput);
    }
    guarded("GIF", || convert(data, limits, multithread))
}

fn convert(data: &[u8], limits: &Limits, multithread: bool) -> Result<Vec<u8>> {
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::Indexed);
    let mem = limits.max_pixels.saturating_mul(4).max(1);
    opts.set_memory_limit(MemoryLimit::Bytes(NonZeroU64::new(mem).unwrap()));
    let mut dec = opts
        .read_info(Cursor::new(data))
        .map_err(|e| Error::Decode(format!("GIF: {e}")))?;

    let global_palette = dec.global_palette().map(|p| p.to_vec());
    let bg_index = dec.bg_color().unwrap_or(0);
    let repeat = dec.repeat();
    crate::decode::check_icc(dec.icc_profile())?;
    let icc = dec.icc_profile().map(|p| p.to_vec());
    let (mut sw, mut sh) = (dec.width() as usize, dec.height() as usize);
    if sw > 0 && sh > 0 {
        // Reject before any frame buffer is allocated.
        limits.check(sw as u64, sh as u64)?;
    }

    let mut enc: Option<AnimEncoder> = None;
    let mut curr: Vec<u32> = Vec::new();
    let mut prev: Vec<u32> = Vec::new();
    let mut timestamp: i64 = 0;
    let mut frames: u32 = 0;

    while let Some(frame) = dec.read_next_frame().map_err(|e| Error::Decode(format!("GIF: {e}")))? {
        if frames == 0 {
            // Some broken GIFs report a 0x0 logical screen (gif2webp fixes this up).
            if sw == 0 || sh == 0 {
                sw = frame.width as usize;
                sh = frame.height as usize;
            }
            limits.check(sw as u64, sh as u64)?;
            curr = vec![TRANSPARENT; sw * sh];
            prev = curr.clone();
            let bgcolor = background_color(global_palette.as_deref(), bg_index, frame.transparent);
            enc = Some(AnimEncoder::new(sw, sh, bgcolor, multithread)?);
        }
        if frames >= limits.max_frames {
            return Err(Error::TooLarge {
                width: sw as u64,
                height: sh as u64,
                reason: format!("more than {} frames", limits.max_frames),
            });
        }
        // Every frame is composited on the whole screen and encoded: bound the total work, not only each frame.
        let budget = limits.max_pixels.saturating_mul(crate::decode::ANIMATION_BUDGET);
        if (frames as u64 + 1).saturating_mul((sw * sh) as u64) > budget {
            return Err(Error::TooLarge {
                width: sw as u64,
                height: sh as u64,
                reason: format!(
                    "{} frames of {sw}x{sh} exceed {} pixels in all ({}x max_pixels)",
                    frames + 1,
                    budget,
                    crate::decode::ANIMATION_BUDGET
                ),
            });
        }

        // A zero-sized sub-rectangle means "the whole screen" (gif2webp).
        let (fx, fy) = (frame.left as usize, frame.top as usize);
        let (fw, fh) = if frame.width == 0 || frame.height == 0 {
            (sw, sh)
        } else {
            (frame.width as usize, frame.height as usize)
        };
        if fx + fw > sw || fy + fh > sh {
            return Err(Error::Decode(format!(
                "GIF: frame {fw}x{fh} at {fx},{fy} is outside the {sw}x{sh} screen"
            )));
        }
        let palette = frame
            .palette
            .as_deref()
            .or(global_palette.as_deref())
            .ok_or_else(|| Error::Decode("GIF: frame without a color table".into()))?;
        let indices: &[u8] = &frame.buffer;
        if indices.len() < fw * fh {
            return Err(Error::Decode("GIF: truncated frame".into()));
        }

        // GIFReadFrame + GIFBlendFrames: opaque pixels of the rectangle land on the canvas.
        for y in 0..fh {
            for x in 0..fw {
                let px = remap(palette, indices[y * fw + x], frame.transparent);
                if px >> 24 != 0 {
                    curr[(fy + y) * sw + fx + x] = px;
                }
            }
        }

        enc.as_mut().unwrap().add(&curr, clamp_ms(timestamp))?;
        frames += 1;

        // GIFDisposeFrame, then GIFCopyPixels(curr -> prev).
        match frame.dispose {
            DisposalMethod::Background => {
                for y in fy..fy + fh {
                    curr[y * sw + fx..y * sw + fx + fw].fill(TRANSPARENT);
                }
            }
            DisposalMethod::Previous => {
                for y in fy..fy + fh {
                    let r = y * sw + fx..y * sw + fx + fw;
                    curr[r.clone()].copy_from_slice(&prev[r]);
                }
            }
            _ => {}
        }
        prev.copy_from_slice(&curr);

        // Frames with a small or no duration play at 100 ms, like browsers do.
        let mut duration = frame.delay as i64 * 10;
        if duration <= 10 {
            duration = 100;
        }
        timestamp += duration;
    }

    let enc = enc.ok_or_else(|| Error::Decode("GIF: no frames".into()))?;

    // gif2webp's loop-count rules (loop_compatibility off).
    let (mut stored, mut loop_count) = match repeat {
        Repeat::Infinite => (true, 0u32),
        Repeat::Finite(0) => (false, 0), // no NETSCAPE2.0 extension
        Repeat::Finite(n) => (true, n as u32),
    };
    if frames == 1 {
        loop_count = 0;
    } else if !stored {
        stored = true;
        loop_count = 1;
    } else if loop_count > 0 && loop_count < 65535 {
        loop_count += 1;
    }
    if loop_count == 0 {
        stored = false;
    }

    enc.finish(clamp_ms(timestamp), stored.then_some(loop_count), icc.as_deref())
}

fn clamp_ms(t: i64) -> i32 {
    t.min(i32::MAX as i64) as i32
}

/// gifdec.c Remap(): palette index -> 0xAARRGGBB, transparent index -> 0.
fn remap(palette: &[u8], index: u8, transparent: Option<u8>) -> u32 {
    if Some(index) == transparent {
        return TRANSPARENT;
    }
    let i = index as usize * 3;
    match palette.get(i..i + 3) {
        Some(c) => 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32,
        None => TRANSPARENT,
    }
}

/// gifdec.c GIFGetBackgroundColor().
fn background_color(global: Option<&[u8]>, bg_index: usize, transparent: Option<u8>) -> u32 {
    if transparent.map(|t| t as usize) == Some(bg_index) {
        return TRANSPARENT;
    }
    match global.and_then(|p| p.get(bg_index * 3..bg_index * 3 + 3)) {
        Some(c) => 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32,
        None => WHITE,
    }
}
