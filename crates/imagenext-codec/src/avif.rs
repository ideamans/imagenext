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
    /// `avifenc -s 9 --yuv 420 --cicp 1/13/6 --autotiling` (default jobs 16). modernimage's preset asks for
    /// 64 x 64 tiles instead: larger files at the same speed, and more tiles than aom can pack (see `encode`).
    Fast,
}

struct Params {
    speed: i32,
    yuv420: bool,
    depth: i32, // 0 = source depth (8 -> 8, 16 -> 12)
    cicp: (i32, i32, i32),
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
                default_jobs: Some(16),
            },
            Preset::Compact => Params {
                speed: 0,
                yuv420: false,
                depth: 10,
                cicp: (1, 1, 1),
                default_jobs: None,
            },
            Preset::Fast => Params {
                speed: 9,
                yuv420: true,
                depth: 0,
                cicp: (1, 13, 6),
                default_jobs: Some(16),
            },
        }
    }
}

/// The largest width or height AV1 can code.
pub const MAX_DIMENSION: usize = 65536;

/// Encodes a decoded still image. `quality` is 0..=100 (avifenc `-q`).
/// `jobs` 0 selects the preset default.
///
/// Every preset uses libavif's automatic tiling, which aims at 8 tiles at most. Never ask for a fixed grid: with
/// several threads aom crashes above 512 tiles (`MAX_TILES`).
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

#[cfg(test)]
mod tests {
    use super::*;

    /// With a fixed 64 x 64 grid, 1500x1500 was 24 x 24 = 576 tiles and crashed with two threads or more.
    #[test]
    fn fast_encodes_large_images_with_threads() {
        let (width, height) = (1500, 1500);
        let mut s = 1u32;
        let pixels = (0..width * height * 3)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 24) as u8
            })
            .collect();
        let image = Image {
            width,
            height,
            channels: 3,
            bit_depth: 8,
            pixels,
            icc: None,
            notes: Vec::new(),
        };
        assert!(encode(&image, Preset::Fast, 50, 16).is_ok());
    }
}
