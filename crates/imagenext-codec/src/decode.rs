//! Memory-safe decoding of untrusted input (JPEG, PNG) into packed pixels, with
//! everything a browser would apply to the original baked in: orientation,
//! CMYK / grayscale profiles, PNG gAMA + cHRM and cICP.
//!
//! No C parser ever sees the input bytes: JPEG is decoded by `zune-jpeg`,
//! PNG by `png`, GIF by `gif` (see `gif.rs`), ICC profiles by `moxcms`.
//! The C encoders only receive the pixels produced here.

use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};

use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::color::{self, Cicp, IccPolicy, IccSpace};
use crate::error::{Error, Result};
use crate::orient;

/// Input formats recognized by their magic bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Gif,
}

impl Format {
    /// Detects the format from the leading bytes (the extension is not trusted).
    pub fn detect(data: &[u8]) -> Option<Format> {
        if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Format::Jpeg)
        } else if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Format::Png)
        } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
            Some(Format::Gif)
        } else {
            None
        }
    }
}

/// Safety limits applied while decoding.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Maximum width x height (per frame for GIF). Guards against decompression bombs.
    pub max_pixels: u64,
    /// Maximum number of GIF frames.
    pub max_frames: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_pixels: 50_000_000,
            max_frames: 10_000,
        }
    }
}

/// The largest ICC profile accepted (real profiles are a few KB to about 1 MB). A larger one (a PNG `iCCP` chunk
/// that inflates to hundreds of MB) is refused, so the original is served, rather than copied into the output.
pub const MAX_ICC_BYTES: usize = 4 << 20;

/// An animation may composite at most this many times `max_pixels` in all (frames x screen): a 7000x7000 screen with
/// many 1x1 frames costs the whole screen per frame (about 0.4 s each) for a file of a few KB.
pub const ANIMATION_BUDGET: u64 = 20;

pub(crate) fn check_icc(icc: Option<&[u8]>) -> Result<()> {
    match icc {
        Some(p) if p.len() > MAX_ICC_BYTES => Err(Error::Unsupported(format!(
            "ICC profile of {} bytes (more than {MAX_ICC_BYTES})",
            p.len()
        ))),
        _ => Ok(()),
    }
}

impl Limits {
    pub(crate) fn check(&self, width: u64, height: u64) -> Result<()> {
        if width == 0 || height == 0 {
            return Err(Error::Decode(format!("invalid dimensions {width}x{height}")));
        }
        if width.saturating_mul(height) > self.max_pixels {
            return Err(Error::TooLarge {
                width,
                height,
                reason: format!("exceeds max_pixels {}", self.max_pixels),
            });
        }
        Ok(())
    }
}

/// Options for decoding a still image.
#[derive(Debug, Clone, Copy, Default)]
pub struct DecodeOptions {
    pub limits: Limits,
    /// Keep 16-bit PNG samples (for AVIF). Otherwise samples are reduced to
    /// 8 bits by taking the high byte, like libpng's strip_16 (what cwebp reads).
    pub keep_16bit: bool,
    pub icc: IccPolicy,
}

/// Something the conversion did to the input's metadata or color, worth logging.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    /// The EXIF orientation (2..=8) was applied to the pixels.
    OrientationApplied(u16),
    /// EXIF metadata was not carried over.
    ExifDropped,
    /// XMP metadata was not carried over.
    XmpDropped,
    /// The RGB ICC profile is embedded in the output.
    IccKept,
    /// The pixels were converted to sRGB with the embedded profile; the output has no profile.
    IccConvertedToSrgb(IccSpace),
    /// The embedded profile was dropped (does not match the pixels, or is not a valid profile).
    /// Browsers ignore such profiles too.
    IccDropped(String),
    /// A CMYK JPEG without a profile was converted with the naive formula (as browsers do).
    CmykWithoutProfile,
    /// PNG gAMA + cHRM (no iCCP / sRGB / cICP) were applied to the pixels, as Chrome does.
    PngColorChunksApplied,
    /// PNG gAMA without cHRM was not applied (Chrome ignores it; Firefox applies it).
    PngGammaIgnored(f32),
    /// A PNG cICP chunk (SDR, non-sRGB) was turned into an embedded ICC profile.
    CicpToIcc,
    /// An HDR gain map (Ultra HDR / ISO 21496-1) was dropped; the SDR base image is kept.
    GainMapDropped,
    /// 16-bit samples were reduced to 8 bits.
    DepthReduced,
}

/// A decoded still image: RGB (3 channels) or RGBA (4 channels), packed rows,
/// orientation applied, sRGB unless `icc` (an RGB profile) says otherwise.
///
/// Samples are 8-bit, or 16-bit (native-endian `u16`, two bytes per sample)
/// when a 16-bit PNG was decoded with `keep_16bit`.
#[derive(Debug, Clone)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    /// 8 or 16.
    pub bit_depth: u8,
    pub pixels: Vec<u8>,
    /// An RGB ICC profile to embed in the output.
    pub icc: Option<Vec<u8>>,
    pub notes: Vec<Note>,
}

impl Image {
    pub fn bytes_per_sample(&self) -> usize {
        if self.bit_depth > 8 {
            2
        } else {
            1
        }
    }

    pub fn stride(&self) -> usize {
        self.width * self.channels * self.bytes_per_sample()
    }

    /// Drops a fully opaque alpha channel (RGBA -> RGB).
    fn drop_opaque_alpha(mut self) -> Self {
        if self.channels != 4 {
            return self;
        }
        let bps = self.bytes_per_sample();
        let px = 4 * bps;
        let alpha = 3 * bps;
        if self
            .pixels
            .chunks_exact(px)
            .all(|p| p[alpha..].iter().all(|&b| b == 0xFF))
        {
            let mut rgb = Vec::with_capacity(self.width * self.height * 3 * bps);
            for p in self.pixels.chunks_exact(px) {
                rgb.extend_from_slice(&p[..alpha]);
            }
            self.pixels = rgb;
            self.channels = 3;
        }
        self
    }
}

/// Runs a decoder, turning a panic inside it into `Error::Decode`.
pub(crate) fn guarded<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => Err(Error::Decode(format!("{what} decoder panicked"))),
    }
}

/// Decodes a JPEG or PNG still image to 8-bit samples, keeping RGB profiles.
pub fn decode_still(data: &[u8], limits: &Limits) -> Result<Image> {
    decode_with(
        data,
        &DecodeOptions {
            limits: *limits,
            ..DecodeOptions::default()
        },
    )
}

/// Like [`decode_still`], but a 16-bit PNG keeps its 16-bit samples (what
/// avifenc reads; it then encodes such images at 12 bits).
pub fn decode_still_high_depth(data: &[u8], limits: &Limits) -> Result<Image> {
    decode_with(
        data,
        &DecodeOptions {
            limits: *limits,
            keep_16bit: true,
            ..DecodeOptions::default()
        },
    )
}

/// Decodes a JPEG or PNG still image.
pub fn decode_with(data: &[u8], opts: &DecodeOptions) -> Result<Image> {
    if data.is_empty() {
        return Err(Error::EmptyInput);
    }
    match Format::detect(data) {
        Some(Format::Jpeg) => guarded("JPEG", || decode_jpeg(data, opts)),
        Some(Format::Png) => guarded("PNG", || decode_png(data, opts)),
        Some(Format::Gif) => Err(Error::Unsupported("GIF is not a still image input".into())),
        None => Err(Error::Unsupported("unknown input format".into())),
    }
}

// ---------------------------------------------------------------------------
// Shared color stage

/// Pixels in their decoded layout, before color handling.
struct Raw {
    width: usize,
    height: usize,
    /// 1 gray, 2 gray+alpha, 3 RGB, 4 RGBA.
    channels: usize,
    bps: usize,
    pixels: Vec<u8>,
}

/// Expands gray / gray+alpha to RGB / RGBA (any sample size).
fn gray_to_rgb(raw: Raw) -> Raw {
    if raw.channels > 2 {
        return raw;
    }
    let bps = raw.bps;
    let src_px = raw.channels * bps;
    let mut out = Vec::with_capacity(raw.pixels.len() / raw.channels * (raw.channels + 2));
    for s in raw.pixels.chunks_exact(src_px) {
        for _ in 0..3 {
            out.extend_from_slice(&s[..bps]);
        }
        if raw.channels == 2 {
            out.extend_from_slice(&s[bps..]);
        }
    }
    Raw {
        channels: raw.channels + 2,
        pixels: out,
        ..raw
    }
}

/// Applies (or attaches) an ICC profile found in the file.
fn apply_icc(raw: Raw, icc: Vec<u8>, policy: IccPolicy, notes: &mut Vec<Note>) -> (Raw, Option<Vec<u8>>) {
    let gray_pixels = raw.channels <= 2;
    match color::icc_space(&icc) {
        None => {
            notes.push(Note::IccDropped("not a valid ICC profile".into()));
            (gray_to_rgb(raw), None)
        }
        Some(IccSpace::Rgb) if !gray_pixels && policy == IccPolicy::Keep => {
            notes.push(Note::IccKept);
            (raw, Some(icc))
        }
        Some(space @ (IccSpace::Rgb | IccSpace::Gray)) if (space == IccSpace::Gray) == gray_pixels => {
            // Gray profiles are always converted (WebP has no gray mode); RGB
            // profiles when asked to.
            match convert(&raw, &icc) {
                Ok(pixels) => {
                    notes.push(Note::IccConvertedToSrgb(space));
                    let channels = color::srgb_channels(raw.channels, false);
                    (
                        Raw {
                            channels,
                            pixels,
                            ..raw
                        },
                        None,
                    )
                }
                Err(e) => {
                    notes.push(Note::IccDropped(e.to_string()));
                    (gray_to_rgb(raw), None)
                }
            }
        }
        Some(space) => {
            let pixels = if gray_pixels { "grayscale" } else { "RGB" };
            notes.push(Note::IccDropped(format!("{} profile on {pixels} pixels", space.name())));
            (gray_to_rgb(raw), None)
        }
    }
}

fn convert(raw: &Raw, icc: &[u8]) -> Result<Vec<u8>> {
    let profile = color::parse(icc)?;
    if raw.bps == 2 {
        color::to_srgb_16(&profile, &raw.pixels, raw.channels)
    } else {
        color::to_srgb_8(&profile, &raw.pixels, raw.channels)
    }
}

fn finish(raw: Raw, icc: Option<Vec<u8>>, orientation: u16, keep_16bit: bool, mut notes: Vec<Note>) -> Image {
    let mut raw = gray_to_rgb(raw);
    if raw.bps == 2 && !keep_16bit {
        // High byte of each sample, as libpng's strip_16.
        raw.pixels = raw
            .pixels
            .chunks_exact(2)
            .map(|b| (u16::from_ne_bytes([b[0], b[1]]) >> 8) as u8)
            .collect();
        raw.bps = 1;
        notes.push(Note::DepthReduced);
    }
    let (pixels, width, height) = orient::apply(raw.pixels, raw.width, raw.height, raw.channels * raw.bps, orientation);
    if orientation > 1 && orientation <= 8 {
        notes.push(Note::OrientationApplied(orientation));
    }
    Image {
        width,
        height,
        channels: raw.channels,
        bit_depth: if raw.bps == 2 { 16 } else { 8 },
        pixels,
        icc,
        notes,
    }
    .drop_opaque_alpha()
}

// ---------------------------------------------------------------------------
// JPEG

/// Facts about a JPEG gathered by walking its markers (Rust, bounds-checked).
#[derive(Debug, Default)]
struct JpegMarkers {
    /// Adobe APP14 color transform (0 = none/CMYK, 1 = YCbCr, 2 = YCCK).
    adobe_transform: Option<u8>,
    gain_map: bool,
    /// (horizontal, vertical) sampling factors of each component, from the SOF.
    sampling: Vec<(u8, u8)>,
}

fn scan_jpeg_markers(data: &[u8]) -> JpegMarkers {
    let mut m = JpegMarkers::default();
    let mut pos = 2;
    while pos + 4 <= data.len() {
        if data[pos] != 0xFF {
            break;
        }
        let marker = data[pos + 1];
        if marker == 0xFF {
            pos += 1;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            break; // start of scan / end of image
        }
        let len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        let Some(body) = data.get(pos + 4..pos + 2 + len.max(2)) else {
            break;
        };
        match marker {
            0xEE if body.starts_with(b"Adobe") && body.len() >= 12 => m.adobe_transform = Some(body[11]),
            0xE1 if body.starts_with(b"http://ns.adobe.com/xap/1.0/\0") => {
                if contains(body, b"hdrgm:") || contains(body, b"http://ns.adobe.com/hdr-gain-map/") {
                    m.gain_map = true;
                }
            }
            0xE2 if contains(body, b"urn:iso:std:iso:ts:21496:-1") => m.gain_map = true,
            // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
            0xC0..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC && body.len() >= 6 => {
                let n = body[5] as usize;
                m.sampling = body[6..]
                    .chunks_exact(3)
                    .take(n)
                    .map(|c| (c[1] >> 4, c[1] & 0x0F))
                    .collect();
            }
            _ => {}
        }
        pos += 2 + len;
    }
    m
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn jpeg_decode_as(data: &[u8], out: ColorSpace) -> Result<Vec<u8>> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(out)
        .set_max_width(65535)
        .set_max_height(65535);
    let mut dec = JpegDecoder::new_with_options(ZCursor::new(data), options);
    dec.decode().map_err(|e| Error::Decode(format!("JPEG: {e:?}")))
}

fn decode_jpeg(data: &[u8], opts: &DecodeOptions) -> Result<Image> {
    let mut dec = JpegDecoder::new_with_options(
        ZCursor::new(data),
        DecoderOptions::default().set_max_width(65535).set_max_height(65535),
    );
    dec.decode_headers()
        .map_err(|e| Error::Decode(format!("JPEG: {e:?}")))?;
    let info = dec.info().ok_or_else(|| Error::Decode("JPEG: no header".into()))?;
    let (w, h) = (info.width as usize, info.height as usize);
    opts.limits.check(w as u64, h as u64)?;
    let input = dec
        .input_colorspace()
        .ok_or_else(|| Error::Decode("JPEG: no color space".into()))?;
    let icc = dec.icc_profile();
    check_icc(icc.as_deref())?;
    let exif = dec.exif().cloned();
    let has_xmp = dec.xmp().is_some();
    let markers = scan_jpeg_markers(data);
    // zune-jpeg 0.5 decodes a sampling factor of 4 (4:1:1, 4:1:0) to wrong
    // colors instead of failing. Refuse it so the original is served.
    if markers
        .sampling
        .iter()
        .any(|&(h, v)| !(1..=2).contains(&h) || !(1..=2).contains(&v))
    {
        return Err(Error::Unsupported(format!(
            "JPEG chroma sampling factors {:?} (only 1 and 2 are decoded reliably)",
            markers.sampling
        )));
    }

    let mut notes = Vec::new();
    if markers.gain_map {
        notes.push(Note::GainMapDropped);
    }
    if exif.is_some() {
        notes.push(Note::ExifDropped);
    }
    if has_xmp {
        notes.push(Note::XmpDropped);
    }
    let orientation = exif.as_deref().map(orient::exif_orientation).unwrap_or(1);
    let expect = |px: &Vec<u8>, ch: usize| -> Result<()> {
        if px.len() != w * h * ch {
            return Err(Error::Decode(format!(
                "JPEG: unexpected output size {} for {w}x{h}x{ch}",
                px.len()
            )));
        }
        Ok(())
    };
    let raw = |channels, pixels| Raw {
        width: w,
        height: h,
        channels,
        bps: 1,
        pixels,
    };

    let (raw, icc) = match input {
        ColorSpace::CMYK | ColorSpace::YCCK => {
            let cmyk_profile = icc
                .as_deref()
                .filter(|p| color::icc_space(p) == Some(IccSpace::Cmyk))
                .map(color::parse);
            match cmyk_profile {
                Some(Ok(profile)) => {
                    let cmyk = jpeg_cmyk(data, input, markers.adobe_transform.is_some())?;
                    expect(&cmyk, 4)?;
                    let rgb = color::to_srgb_8(&profile, &cmyk, 4)?;
                    notes.push(Note::IccConvertedToSrgb(IccSpace::Cmyk));
                    (raw(3, rgb), None)
                }
                other => {
                    if let Some(Err(e)) = other {
                        notes.push(Note::IccDropped(e.to_string()));
                    } else if icc.is_some() {
                        notes.push(Note::IccDropped("profile does not describe CMYK".into()));
                    }
                    notes.push(Note::CmykWithoutProfile);
                    let rgb = jpeg_decode_as(data, ColorSpace::RGB)?;
                    expect(&rgb, 3)?;
                    (raw(3, rgb), None)
                }
            }
        }
        ColorSpace::Luma => {
            let gray = jpeg_decode_as(data, ColorSpace::Luma)?;
            expect(&gray, 1)?;
            match icc {
                Some(p) => apply_icc(raw(1, gray), p, opts.icc, &mut notes),
                None => (raw(1, gray), None),
            }
        }
        _ => {
            let rgb = jpeg_decode_as(data, ColorSpace::RGB)?;
            expect(&rgb, 3)?;
            match icc {
                Some(p) => apply_icc(raw(3, rgb), p, opts.icc, &mut notes),
                None => (raw(3, rgb), None),
            }
        }
    };
    Ok(finish(raw, icc, orientation, opts.keep_16bit, notes))
}

/// Decodes a CMYK / YCCK JPEG to CMYK with 0 = no ink (what ICC profiles expect).
fn jpeg_cmyk(data: &[u8], input: ColorSpace, adobe: bool) -> Result<Vec<u8>> {
    // The raw components, as stored (no color conversion).
    let mut px = jpeg_decode_as(data, input)?;
    if input == ColorSpace::YCCK {
        // libjpeg's ycck_cmyk_convert: C,M,Y = 255 - (YCbCr -> RGB); K unchanged.
        for p in px.chunks_exact_mut(4) {
            let (y, cb, cr) = (p[0] as f32, p[1] as f32 - 128.0, p[2] as f32 - 128.0);
            let r = y + 1.402 * cr;
            let g = y - 0.344_136 * cb - 0.714_136 * cr;
            let b = y + 1.772 * cb;
            p[0] = 255 - r.round().clamp(0.0, 255.0) as u8;
            p[1] = 255 - g.round().clamp(0.0, 255.0) as u8;
            p[2] = 255 - b.round().clamp(0.0, 255.0) as u8;
        }
    }
    if adobe {
        // Adobe (Photoshop) writes CMYK inverted: 255 = no ink.
        for v in px.iter_mut() {
            *v = 255 - *v;
        }
    }
    Ok(px)
}

// ---------------------------------------------------------------------------
// PNG

fn decode_png(data: &[u8], opts: &DecodeOptions) -> Result<Image> {
    let mut dec = png::Decoder::new_with_limits(
        Cursor::new(data),
        png::Limits {
            bytes: opts.limits.max_pixels.saturating_mul(8).min(usize::MAX as u64) as usize,
        },
    );
    // libpng's expand (palette / low bit depths / tRNS); 16-bit is reduced later.
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().map_err(|e| Error::Decode(format!("PNG: {e}")))?;

    // Everything here comes from chunks before the first IDAT, which is also
    // where browsers require eXIf to be.
    let info = reader.info();
    let (w, h) = (info.width as u64, info.height as u64);
    if info.animation_control.is_some() {
        // Converting only the first frame would silently drop the animation.
        return Err(Error::Unsupported("animated PNG (APNG)".into()));
    }
    opts.limits.check(w, h)?;
    check_icc(info.icc_profile.as_deref())?;
    let icc = info.icc_profile.as_ref().map(|c| c.to_vec());
    let srgb = info.srgb.is_some();
    let gamma = info.gama_chunk.map(|g| g.into_value());
    let chrm = info.chrm_chunk.map(|c| {
        let p = |(x, y): (png::ScaledFloat, png::ScaledFloat)| (x.into_value(), y.into_value());
        (p(c.white), [p(c.red), p(c.green), p(c.blue)])
    });
    let cicp = info.coding_independent_code_points.map(|c| {
        (
            c.color_primaries,
            c.transfer_function,
            c.matrix_coefficients,
            c.is_video_full_range_image,
        )
    });
    let exif = info.exif_metadata.as_ref().map(|c| c.to_vec());
    let has_xmp = info.utf8_text.iter().any(|t| t.keyword == "XML:com.adobe.xmp");

    let mut notes = Vec::new();
    if exif.is_some() {
        notes.push(Note::ExifDropped);
    }
    if has_xmp {
        notes.push(Note::XmpDropped);
    }
    let orientation = exif.as_deref().map(orient::exif_orientation).unwrap_or(1);

    let size = reader.output_buffer_size().ok_or_else(|| Error::TooLarge {
        width: w,
        height: h,
        reason: "buffer size overflow".into(),
    })?;
    let mut buf = vec![0u8; size];
    let out = reader
        .next_frame(&mut buf)
        .map_err(|e| Error::Decode(format!("PNG: {e}")))?;
    let (w, h) = (out.width as usize, out.height as usize);
    let bps = if out.bit_depth == png::BitDepth::Sixteen { 2 } else { 1 };
    let channels = match out.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(Error::Decode("PNG: palette was not expanded".into())),
    };
    // Repack rows (they may be padded) and turn 16-bit big-endian into native-endian.
    let mut pixels = Vec::with_capacity(w * h * channels * bps);
    for row in buf.chunks(out.line_size).take(h) {
        let row = &row[..w * channels * bps];
        if bps == 2 {
            for s in row.chunks_exact(2) {
                pixels.extend_from_slice(&u16::from_be_bytes([s[0], s[1]]).to_ne_bytes());
            }
        } else {
            pixels.extend_from_slice(row);
        }
    }
    let raw = Raw {
        width: w,
        height: h,
        channels,
        bps,
        pixels,
    };

    // Color: cICP > iCCP > sRGB > gAMA/cHRM, the PNG Third Edition precedence.
    let (raw, icc) = if let Some((cp, tc, mc, full)) = cicp {
        match color::png_cicp(cp, tc, mc, full) {
            Cicp::Srgb => (raw, None),
            Cicp::Unsupported(why) => return Err(Error::Unsupported(format!("PNG: {why}"))),
            Cicp::Sdr(profile) => {
                let icc = color::encode(&profile)?;
                notes.push(Note::CicpToIcc);
                apply_icc(gray_to_rgb(raw), icc, opts.icc, &mut notes)
            }
        }
    } else if let Some(icc) = icc {
        apply_icc(raw, icc, opts.icc, &mut notes)
    } else if srgb {
        (raw, None)
    } else if let Some(gamma) = gamma.filter(|g| *g > 0.0) {
        if color::png_chunks_are_srgb(gamma, chrm) {
            (raw, None)
        } else if let Some((white, prim)) = chrm {
            let profile = color::profile_from_png_chunks(gamma, white, prim);
            let raw = gray_to_rgb(raw);
            let pixels = if raw.bps == 2 {
                color::to_srgb_16(&profile, &raw.pixels, raw.channels)?
            } else {
                color::to_srgb_8(&profile, &raw.pixels, raw.channels)?
            };
            notes.push(Note::PngColorChunksApplied);
            (Raw { pixels, ..raw }, None)
        } else {
            notes.push(Note::PngGammaIgnored(gamma));
            (raw, None)
        }
    } else {
        (raw, None)
    };
    Ok(finish(raw, icc, orientation, opts.keep_16bit, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_formats() {
        assert_eq!(Format::detect(b"\xFF\xD8\xFF\xE0"), Some(Format::Jpeg));
        assert_eq!(Format::detect(b"\x89PNG\r\n\x1a\nxxxx"), Some(Format::Png));
        assert_eq!(Format::detect(b"GIF89a.."), Some(Format::Gif));
        assert_eq!(Format::detect(b"RIFF....WEBP"), None);
        assert_eq!(Format::detect(b""), None);
    }

    #[test]
    fn rejects_garbage() {
        let l = Limits::default();
        assert_eq!(decode_still(b"", &l).unwrap_err(), Error::EmptyInput);
        assert!(matches!(decode_still(b"hello", &l), Err(Error::Unsupported(_))));
        assert!(matches!(
            decode_still(b"\xFF\xD8\xFF\xE0\0\0", &l),
            Err(Error::Decode(_))
        ));
        assert!(matches!(
            decode_still(b"\x89PNG\r\n\x1a\n\0\0", &l),
            Err(Error::Decode(_))
        ));
    }

    #[test]
    fn marker_scan_is_bounds_safe() {
        for data in [
            &b"\xFF\xD8"[..],
            b"\xFF\xD8\xFF\xEE\xFF\xFF",
            b"\xFF\xD8\xFF\xEE\x00\x02",
            b"\xFF\xD8\xFF",
        ] {
            let _ = scan_jpeg_markers(data);
        }
        let mut adobe = b"\xFF\xD8\xFF\xEE\x00\x0EAdobe\x00\x64\x00\x00\x00\x00\x02".to_vec();
        adobe.extend_from_slice(b"\xFF\xDA");
        assert_eq!(scan_jpeg_markers(&adobe).adobe_transform, Some(2));
    }
}
