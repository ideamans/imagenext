//! WebP encoding with cwebp / gif2webp default settings.

use std::ffi::c_void;
use std::ptr;

use crate::decode::Image;
use crate::error::{Error, Result};
use crate::ffi::{self, ErrBuf};

/// WebP's hard limit on either dimension.
pub const MAX_DIMENSION: usize = 16383;

/// Still-image mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// `cwebp -q <quality>` (0..=100).
    Lossy { quality: f32 },
    /// `cwebp -lossless`.
    Lossless,
}

fn check_dimensions(width: usize, height: usize) -> Result<()> {
    if width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(Error::TooLarge {
            width: width as u64,
            height: height as u64,
            reason: format!("WebP allows at most {MAX_DIMENSION} pixels per side"),
        });
    }
    Ok(())
}

/// Encodes a decoded still image, keeping its ICC profile
/// (`cwebp -q <q> | -lossless  -metadata icc [-mt]`).
pub fn encode(image: &Image, mode: Mode, multithread: bool) -> Result<Vec<u8>> {
    check_dimensions(image.width, image.height)?;
    if image.bit_depth != 8 {
        return Err(Error::Unsupported(
            "WebP takes 8-bit samples; decode with decode_still".into(),
        ));
    }
    let (lossless, quality) = match mode {
        Mode::Lossy { quality } => (0, quality.clamp(0.0, 100.0)),
        Mode::Lossless => (1, 0.0),
    };
    let icc = image.icc.as_deref().unwrap_or(&[]);
    let mut out = ptr::null_mut();
    let mut out_size = 0usize;
    let mut err = ErrBuf::new();
    // SAFETY: `pixels` holds height rows of `stride` bytes; the shim only reads it.
    let ok = unsafe {
        ffi::inx_webp_encode(
            image.pixels.as_ptr(),
            image.width as i32,
            image.height as i32,
            image.stride() as i32,
            image.channels as i32,
            lossless,
            quality,
            multithread as i32,
            if icc.is_empty() { ptr::null() } else { icc.as_ptr() },
            icc.len(),
            &mut out,
            &mut out_size,
            err.ptr(),
            err.len(),
        )
    };
    if ok == 0 {
        return Err(Error::Encode(err.message()));
    }
    // SAFETY: on success the shim returns a malloc'd buffer of out_size bytes.
    Ok(unsafe { ffi::take_buffer(out, out_size) })
}

/// Incremental animated-WebP encoder fed with full-canvas frames.
pub(crate) struct AnimEncoder {
    handle: *mut c_void,
    width: usize,
    height: usize,
}

impl AnimEncoder {
    pub fn new(width: usize, height: usize, bgcolor: u32, multithread: bool) -> Result<Self> {
        check_dimensions(width, height)?;
        let mut err = ErrBuf::new();
        // SAFETY: plain values; the handle is owned by the returned struct.
        let handle = unsafe {
            ffi::inx_anim_new(
                width as i32,
                height as i32,
                bgcolor,
                multithread as i32,
                err.ptr(),
                err.len(),
            )
        };
        if handle.is_null() {
            return Err(Error::Encode(err.message()));
        }
        Ok(AnimEncoder { handle, width, height })
    }

    /// Adds a frame of `width*height` 0xAARRGGBB pixels shown from `timestamp_ms`.
    pub fn add(&mut self, argb: &[u32], timestamp_ms: i32) -> Result<()> {
        assert_eq!(argb.len(), self.width * self.height);
        let mut err = ErrBuf::new();
        // SAFETY: argb holds width*height pixels; the shim copies them.
        let ok = unsafe { ffi::inx_anim_add(self.handle, argb.as_ptr(), timestamp_ms, err.ptr(), err.len()) };
        if ok == 0 {
            return Err(Error::Encode(err.message()));
        }
        Ok(())
    }

    /// Assembles the file. `loop_count` is written only when `Some`.
    pub fn finish(self, end_timestamp_ms: i32, loop_count: Option<u32>, icc: Option<&[u8]>) -> Result<Vec<u8>> {
        let icc = icc.unwrap_or(&[]);
        let mut out = ptr::null_mut();
        let mut out_size = 0usize;
        let mut err = ErrBuf::new();
        // SAFETY: the handle is valid until Drop; the shim returns a malloc'd buffer.
        let ok = unsafe {
            ffi::inx_anim_finish(
                self.handle,
                end_timestamp_ms,
                loop_count.is_some() as i32,
                loop_count.unwrap_or(0) as i32,
                if icc.is_empty() { ptr::null() } else { icc.as_ptr() },
                icc.len(),
                &mut out,
                &mut out_size,
                err.ptr(),
                err.len(),
            )
        };
        if ok == 0 {
            return Err(Error::Encode(err.message()));
        }
        Ok(unsafe { ffi::take_buffer(out, out_size) })
    }
}

impl Drop for AnimEncoder {
    fn drop(&mut self) {
        // SAFETY: the handle came from inx_anim_new and is freed exactly once.
        unsafe { ffi::inx_anim_free(self.handle) }
    }
}
