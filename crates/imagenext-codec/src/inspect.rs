//! Decoding of the formats we produce, to measure what we produced
//! (tests and `imagenext verify`). Only ever fed our own output.

use std::ptr;

use crate::error::{Error, Result};
use crate::ffi::{self, ErrBuf};

/// 8-bit RGBA pixels.
#[derive(Debug, Clone)]
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Decodes a still WebP (or the first frame of an animation) to RGBA.
pub fn webp_rgba(data: &[u8]) -> Result<Rgba> {
    let (mut w, mut h) = (0, 0);
    let mut out = ptr::null_mut();
    // SAFETY: libwebp reads `data`; the result is freed with WebPFree.
    let ok = unsafe { ffi::inx_webp_decode_rgba(data.as_ptr(), data.len(), &mut w, &mut h, &mut out) };
    if ok == 0 {
        return Err(Error::Decode("WebP decode failed".into()));
    }
    let len = w as usize * h as usize * 4;
    let pixels = unsafe {
        let v = std::slice::from_raw_parts(out, len).to_vec();
        ffi::inx_webp_free_decoded(out);
        v
    };
    Ok(Rgba {
        width: w as usize,
        height: h as usize,
        pixels,
    })
}

/// A decoded animation: every frame on the full canvas.
#[derive(Debug, Clone)]
pub struct Animation {
    pub width: usize,
    pub height: usize,
    pub loop_count: u32,
    /// (end timestamp in ms, RGBA canvas) per frame.
    pub frames: Vec<(i32, Vec<u8>)>,
}

/// Decodes every frame of a WebP (still images yield one frame).
pub fn webp_animation(data: &[u8]) -> Result<Animation> {
    let (mut w, mut h, mut n, mut lc) = (0, 0, 0, 0);
    let mut out = ptr::null_mut();
    let mut ts = ptr::null_mut();
    // SAFETY: the shim allocates `out` (n*w*h*4) and `ts` (n ints) with malloc.
    let ok = unsafe {
        ffi::inx_webp_anim_decode(
            data.as_ptr(),
            data.len(),
            &mut w,
            &mut h,
            &mut n,
            &mut lc,
            &mut out,
            &mut ts,
        )
    };
    if ok == 0 {
        return Err(Error::Decode("WebP animation decode failed".into()));
    }
    let frame_len = w as usize * h as usize * 4;
    let frames = unsafe {
        let px = std::slice::from_raw_parts(out, frame_len * n as usize);
        let times = std::slice::from_raw_parts(ts, n as usize);
        let v = times
            .iter()
            .zip(px.chunks_exact(frame_len))
            .map(|(t, f)| (*t, f.to_vec()))
            .collect();
        ffi::inx_free(out);
        ffi::inx_free(ts as *mut u8);
        v
    };
    Ok(Animation {
        width: w as usize,
        height: h as usize,
        loop_count: lc as u32,
        frames,
    })
}

/// Decodes an AVIF to RGBA.
pub fn avif_rgba(data: &[u8]) -> Result<Rgba> {
    let (mut w, mut h) = (0, 0);
    let mut out = ptr::null_mut();
    let mut err = ErrBuf::new();
    // SAFETY: the shim allocates w*h*4 bytes with malloc on success.
    let ok = unsafe {
        ffi::inx_avif_decode_rgba(
            data.as_ptr(),
            data.len(),
            &mut w,
            &mut h,
            &mut out,
            err.ptr(),
            err.len(),
        )
    };
    if ok == 0 {
        return Err(Error::Decode(err.message()));
    }
    let pixels = unsafe { ffi::take_buffer(out, w as usize * h as usize * 4) };
    Ok(Rgba {
        width: w as usize,
        height: h as usize,
        pixels,
    })
}

/// True when the WebP file carries an `ICCP` chunk equal to `icc`.
pub fn webp_has_icc(data: &[u8], icc: &[u8]) -> bool {
    find_riff_chunk(data, b"ICCP").is_some_and(|c| c == icc)
}

/// Returns the payload of the first RIFF chunk with the given FourCC.
pub fn find_riff_chunk<'a>(data: &'a [u8], fourcc: &[u8; 4]) -> Option<&'a [u8]> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let mut pos = 12;
    while pos + 8 <= data.len() {
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body = data.get(pos + 8..pos + 8 + size)?;
        if &data[pos..pos + 4] == fourcc {
            return Some(body);
        }
        pos += 8 + size + (size & 1);
    }
    None
}
