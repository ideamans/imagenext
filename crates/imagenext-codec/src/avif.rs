//! AVIF encoding with the three avifenc presets defined by modernimage.

use std::ptr;

use crate::decode::Image;
use crate::error::{Error, Result};
use crate::ffi::{self, ErrBuf};

/// Encoder preset. All presets use `-a tune=ssimulacra2` and keep the ICC profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// `avifenc -s 6 --yuv 444 --cicp 1/1/1 --autotiling` (default jobs 16).
    Balanced,
    /// `avifenc -s 0 -d 10 --yuv 444 --cicp 1/1/1 --autotiling` (default jobs: CPU count). Slowest, smallest.
    Compact,
    /// `avifenc -s 9 --yuv 420 --cicp 1/13/6 --tilerowslog2 6 --tilecolslog2 6` (default jobs 16).
    Fast,
}

struct Params {
    speed: i32,
    yuv420: bool,
    depth: i32, // 0 = source depth (8 -> 8, 16 -> 12)
    cicp: (i32, i32, i32),
    auto_tiling: bool,
    tile_log2: (i32, i32),
    default_jobs: Option<i32>, // None = CPU count
}

impl Preset {
    fn params(self) -> Params {
        match self {
            Preset::Balanced => Params {
                speed: 6,
                yuv420: false,
                depth: 0,
                cicp: (1, 1, 1),
                auto_tiling: true,
                tile_log2: (0, 0),
                default_jobs: Some(16),
            },
            Preset::Compact => Params {
                speed: 0,
                yuv420: false,
                depth: 10,
                cicp: (1, 1, 1),
                auto_tiling: true,
                tile_log2: (0, 0),
                default_jobs: None,
            },
            Preset::Fast => Params {
                speed: 9,
                yuv420: true,
                depth: 0,
                cicp: (1, 13, 6),
                auto_tiling: false,
                tile_log2: (6, 6),
                default_jobs: Some(16),
            },
        }
    }
}

/// The largest width or height AV1 can code.
pub const MAX_DIMENSION: usize = 65536;

/// Encodes a decoded still image. `quality` is 0..=100 (avifenc `-q`).
/// `jobs` 0 selects the preset default.
pub fn encode(image: &Image, preset: Preset, quality: u32, jobs: u32) -> Result<Vec<u8>> {
    let p = preset.params();
    let jobs = if jobs > 0 {
        jobs as i32
    } else {
        p.default_jobs.unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get() as i32)
                .unwrap_or(1)
        })
    };
    // The shim takes `int` sizes and libavif does not check `rowBytes`: refuse what does not fit (only reachable
    // with a `max_pixels` raised far above the default) instead of wrapping around.
    let fits = |v: usize| i32::try_from(v).is_ok();
    if !(fits(image.width) && fits(image.height) && fits(image.stride()))
        || image.width > MAX_DIMENSION
        || image.height > MAX_DIMENSION
    {
        return Err(Error::TooLarge {
            width: image.width as u64,
            height: image.height as u64,
            reason: format!("AVIF takes at most {MAX_DIMENSION} pixels a side"),
        });
    }
    let icc = image.icc.as_deref().unwrap_or(&[]);
    let mut out = ptr::null_mut();
    let mut out_size = 0usize;
    let mut err = ErrBuf::new();
    // SAFETY: `pixels` holds height rows of `stride` bytes; the shim only reads it.
    let ok = unsafe {
        ffi::inx_avif_encode(
            image.pixels.as_ptr(),
            image.width as i32,
            image.height as i32,
            image.stride() as i32,
            image.channels as i32,
            image.bit_depth as i32,
            quality.min(100) as i32,
            p.speed,
            p.yuv420 as i32,
            p.depth,
            p.cicp.0,
            p.cicp.1,
            p.cicp.2,
            p.auto_tiling as i32,
            p.tile_log2.0,
            p.tile_log2.1,
            jobs,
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
