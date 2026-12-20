//! # imagenext-codec
//!
//! WebP and AVIF encoding for [image/next](https://github.com/imagenext).
//!
//! * **Untrusted input is decoded in memory-safe Rust** (`zune-jpeg`, `png`,
//!   `gif`). No C parser ever sees the input bytes; the C encoders (libwebp,
//!   libavif + aom) only receive decoded pixels.
//! * **Encoder settings follow `cwebp`, `gif2webp` and `avifenc`**, using the
//!   use cases proven in modernimage-lite. The output is close to (not
//!   byte-identical with) those tools, because the decoders differ.
//! * **The output looks like the original in a browser.** Everything a browser
//!   applies to the original is baked into the pixels (EXIF / PNG eXIf
//!   orientation, CMYK and grayscale ICC profiles, PNG gAMA + cHRM); an RGB
//!   ICC profile is kept (or converted to sRGB, see [`IccPolicy`]). EXIF and
//!   XMP are dropped. What happened is reported in [`Output::notes`].
//!
//! ```no_run
//! use imagenext_codec::{to_avif, to_webp, avif::Preset, webp::Mode, Options};
//!
//! let jpeg = std::fs::read("photo.jpg").unwrap();
//! let opts = Options::default();
//! let webp = to_webp(&jpeg, Mode::Lossy { quality: 80.0 }, &opts).unwrap();
//! let avif = to_avif(&jpeg, Preset::Balanced, 80, &opts).unwrap();
//! std::fs::write("photo.webp", &webp.data).unwrap();
//! println!("{:?}", avif.notes);
//! ```

pub mod avif;
pub mod color;
pub mod decode;
mod error;
mod ffi;
mod gif;
pub mod inspect;
mod orient;
pub mod webp;

pub use color::IccPolicy;
pub use decode::{decode_still, decode_still_high_depth, decode_with, DecodeOptions, Format, Image, Limits, Note};
pub use error::{Error, Result};
pub use gif::gif_to_webp;

/// Options shared by the high-level conversions.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub limits: Limits,
    /// Multi-threaded WebP encoding (`cwebp -mt` / `gif2webp -mt`).
    pub multithread: bool,
    /// AVIF encoder threads (`avifenc -j`); 0 = preset default.
    pub avif_jobs: u32,
    /// What to do with an embedded RGB ICC profile.
    pub icc: IccPolicy,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            limits: Limits::default(),
            multithread: true,
            avif_jobs: 0,
            icc: IccPolicy::Keep,
        }
    }
}

/// An encoded image and what the conversion did to get there.
#[derive(Debug, Clone)]
pub struct Output {
    pub data: Vec<u8>,
    pub notes: Vec<Note>,
}

fn decode_opts(opts: &Options, keep_16bit: bool) -> DecodeOptions {
    DecodeOptions {
        limits: opts.limits,
        keep_16bit,
        icc: opts.icc,
    }
}

/// Converts a JPEG, PNG or GIF to WebP.
///
/// JPEG and PNG are encoded with `mode`. GIF (animated or still) always goes
/// through the gif2webp path, which is lossless; `mode` does not apply to it.
pub fn to_webp(data: &[u8], mode: webp::Mode, opts: &Options) -> Result<Output> {
    match Format::detect(data) {
        Some(Format::Gif) => Ok(Output {
            data: gif_to_webp(data, &opts.limits, opts.multithread)?,
            notes: Vec::new(),
        }),
        _ => {
            let image = decode_with(data, &decode_opts(opts, false))?;
            Ok(Output {
                data: webp::encode(&image, mode, opts.multithread)?,
                notes: image.notes,
            })
        }
    }
}

/// Converts a JPEG or PNG to AVIF. GIF is not supported (returns
/// [`Error::Unsupported`]); serve the original instead.
pub fn to_avif(data: &[u8], preset: avif::Preset, quality: u32, opts: &Options) -> Result<Output> {
    if Format::detect(data) == Some(Format::Gif) {
        return Err(Error::Unsupported("GIF cannot be converted to AVIF".into()));
    }
    let image = decode_with(data, &decode_opts(opts, true))?;
    Ok(Output {
        data: avif::encode(&image, preset, quality, opts.avif_jobs)?,
        notes: image.notes,
    })
}

/// Versions of the bundled encoders.
pub fn versions() -> Versions {
    Versions {
        libwebp: "1.6.0",
        libavif: "1.4.1",
        aom: "3.13.2",
    }
}

/// Versions of the bundled encoder libraries (pinned git submodules).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Versions {
    pub libwebp: &'static str,
    pub libavif: &'static str,
    pub aom: &'static str,
}
