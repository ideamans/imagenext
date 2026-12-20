//! Color management: what to do with the color information of the input so the
//! output looks the same in a browser.
//!
//! WebP and AVIF output is RGB. An embedded ICC profile is kept only when it
//! describes RGB data (or converted to sRGB when asked). Everything else that
//! a browser would apply to the original is baked into sRGB pixels with
//! moxcms (pure Rust): CMYK and grayscale profiles, and PNG gAMA + cHRM.

use moxcms::{
    Chromaticity, CicpColorPrimaries, CicpProfile, ColorPrimaries, ColorProfile, DataColorSpace, Layout,
    MatrixCoefficients, TransferCharacteristics, TransformOptions, XyY,
};

use crate::error::{Error, Result};

/// What to do with an RGB ICC profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IccPolicy {
    /// Keep the profile in the output (`cwebp -metadata icc`, avifenc's default).
    /// Wide-gamut images stay wide-gamut in browsers that color-manage.
    #[default]
    Keep,
    /// Convert the pixels to sRGB and drop the profile. The output then looks
    /// the same in every browser, including ones that ignore embedded profiles,
    /// at the cost of clipping colors outside sRGB.
    ConvertToSrgb,
}

/// The color space an ICC profile describes, read from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IccSpace {
    Rgb,
    Gray,
    Cmyk,
    Other,
}

impl IccSpace {
    pub fn name(self) -> &'static str {
        match self {
            IccSpace::Rgb => "RGB",
            IccSpace::Gray => "gray",
            IccSpace::Cmyk => "CMYK",
            IccSpace::Other => "other",
        }
    }
}

/// Reads the data color space from an ICC header. `None` when the bytes are
/// not an ICC profile at all (too short, no `acsp` signature, bad size).
pub fn icc_space(icc: &[u8]) -> Option<IccSpace> {
    if icc.len() < 132 || &icc[36..40] != b"acsp" {
        return None;
    }
    let declared = u32::from_be_bytes([icc[0], icc[1], icc[2], icc[3]]) as usize;
    if declared < 132 || declared > icc.len() {
        return None;
    }
    Some(match &icc[16..20] {
        b"RGB " => IccSpace::Rgb,
        b"GRAY" => IccSpace::Gray,
        b"CMYK" => IccSpace::Cmyk,
        _ => IccSpace::Other,
    })
}

/// Parses a profile with moxcms.
pub fn parse(icc: &[u8]) -> Result<ColorProfile> {
    ColorProfile::new_from_slice(icc).map_err(|e| Error::Decode(format!("ICC profile: {e:?}")))
}

fn layout(channels: usize) -> Result<Layout> {
    Ok(match channels {
        1 => Layout::Gray,
        2 => Layout::GrayAlpha,
        3 => Layout::Rgb,
        4 => Layout::Rgba,
        n => return Err(Error::Decode(format!("unsupported channel count {n}"))),
    })
}

/// Output channels after converting `src_channels` to sRGB (alpha is kept).
pub fn srgb_channels(src_channels: usize, src_is_cmyk: bool) -> usize {
    match (src_channels, src_is_cmyk) {
        (4, true) => 3,
        (1, _) | (3, _) => 3,
        _ => 4,
    }
}

/// Converts 8-bit pixels described by `src` to sRGB. For CMYK sources pass
/// 4-channel CMYK pixels (0 = no ink); the result is RGB.
pub fn to_srgb_8(src: &ColorProfile, pixels: &[u8], channels: usize) -> Result<Vec<u8>> {
    let cmyk = src.color_space == DataColorSpace::Cmyk;
    let src_layout = if cmyk { Layout::Rgba } else { layout(channels)? };
    let out_channels = srgb_channels(channels, cmyk);
    let dst_layout = layout(out_channels)?;
    let t = src
        .create_transform_8bit(
            src_layout,
            &ColorProfile::new_srgb(),
            dst_layout,
            TransformOptions::default(),
        )
        .map_err(|e| Error::Decode(format!("color transform: {e:?}")))?;
    let mut out = vec![0u8; pixels.len() / channels * out_channels];
    t.transform(pixels, &mut out)
        .map_err(|e| Error::Decode(format!("color transform: {e:?}")))?;
    Ok(out)
}

/// Converts 16-bit pixels (native-endian bytes) described by `src` to sRGB.
pub fn to_srgb_16(src: &ColorProfile, pixels: &[u8], channels: usize) -> Result<Vec<u8>> {
    let src_layout = layout(channels)?;
    let out_channels = srgb_channels(channels, false);
    let dst_layout = layout(out_channels)?;
    let t = src
        .create_transform_16bit(
            src_layout,
            &ColorProfile::new_srgb(),
            dst_layout,
            TransformOptions::default(),
        )
        .map_err(|e| Error::Decode(format!("color transform: {e:?}")))?;
    let input: Vec<u16> = pixels
        .chunks_exact(2)
        .map(|b| u16::from_ne_bytes([b[0], b[1]]))
        .collect();
    let mut out = vec![0u16; input.len() / channels * out_channels];
    t.transform(&input, &mut out)
        .map_err(|e| Error::Decode(format!("color transform: {e:?}")))?;
    Ok(out.iter().flat_map(|v| v.to_ne_bytes()).collect())
}

/// Builds the profile a PNG's gAMA + cHRM describe (what Chrome applies to a
/// PNG without iCCP / sRGB / cICP). `gamma` is the file gamma (e.g. 0.45455).
pub fn profile_from_png_chunks(gamma: f32, white: (f32, f32), primaries: [(f32, f32); 3]) -> ColorProfile {
    let mut p = ColorProfile::new_srgb();
    let c = |(x, y): (f32, f32)| Chromaticity { x, y };
    p.update_rgb_colorimetry(
        XyY {
            x: white.0 as f64,
            y: white.1 as f64,
            yb: 1.0,
        },
        ColorPrimaries {
            red: c(primaries[0]),
            green: c(primaries[1]),
            blue: c(primaries[2]),
        },
    );
    let curve = moxcms::curve_from_gamma(1.0 / gamma);
    p.red_trc = Some(curve.clone());
    p.green_trc = Some(curve.clone());
    p.blue_trc = Some(curve);
    p
}

/// PNG cHRM: white point and red / green / blue primaries as (x, y).
pub type PngChromaticities = ((f32, f32), [(f32, f32); 3]);

/// True when gAMA / cHRM values are (close enough to) sRGB, so no conversion is needed.
pub fn png_chunks_are_srgb(gamma: f32, chrm: Option<PngChromaticities>) -> bool {
    let gamma_ok = (gamma - 0.45455).abs() < 0.01;
    let chrm_ok = chrm.is_none_or(|(w, p)| {
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        near(w, (0.3127, 0.3290)) && near(p[0], (0.64, 0.33)) && near(p[1], (0.30, 0.60)) && near(p[2], (0.15, 0.06))
    });
    gamma_ok && chrm_ok
}

/// How a PNG cICP chunk should be handled.
pub enum Cicp {
    /// sRGB: nothing to do.
    Srgb,
    /// SDR with other primaries/transfer: this profile describes the pixels.
    Sdr(Box<ColorProfile>),
    /// HDR (PQ / HLG) or not representable.
    Unsupported(String),
}

/// Interprets a PNG cICP chunk (ITU-T H.273 code points).
pub fn png_cicp(primaries: u8, transfer: u8, matrix: u8, full_range: bool) -> Cicp {
    if matrix != 0 {
        return Cicp::Unsupported(format!("cICP matrix coefficients {matrix} (PNG must be RGB)"));
    }
    if !full_range {
        return Cicp::Unsupported("cICP narrow range".into());
    }
    if transfer == 16 || transfer == 18 {
        return Cicp::Unsupported(format!("HDR transfer function (cICP transfer {transfer})"));
    }
    if primaries == 1 && transfer == 13 {
        return Cicp::Srgb;
    }
    let (Ok(cp), Ok(tc)) = (
        CicpColorPrimaries::try_from(primaries),
        TransferCharacteristics::try_from(transfer),
    ) else {
        return Cicp::Unsupported(format!("cICP {primaries}/{transfer}"));
    };
    let profile = ColorProfile::new_from_cicp(CicpProfile {
        color_primaries: cp,
        transfer_characteristics: tc,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    });
    if profile.red_trc.is_none() {
        return Cicp::Unsupported(format!("cICP {primaries}/{transfer}"));
    }
    Cicp::Sdr(Box::new(profile))
}

/// Encodes a profile as ICC bytes (to attach a synthesized profile).
pub fn encode(profile: &ColorProfile) -> Result<Vec<u8>> {
    profile
        .encode()
        .map_err(|e| Error::Decode(format!("ICC encode: {e:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_classification() {
        let srgb = encode(&ColorProfile::new_srgb()).unwrap();
        assert_eq!(icc_space(&srgb), Some(IccSpace::Rgb));
        let gray = encode(&ColorProfile::new_gray_with_gamma(2.2)).unwrap();
        assert_eq!(icc_space(&gray), Some(IccSpace::Gray));
        assert_eq!(icc_space(b"not a profile"), None);
        let mut truncated = srgb.clone();
        truncated.truncate(200);
        assert_eq!(icc_space(&truncated), None, "declared size larger than data");
    }

    #[test]
    fn srgb_chunks_detected() {
        assert!(png_chunks_are_srgb(0.45455, None));
        assert!(png_chunks_are_srgb(
            0.45455,
            Some(((0.3127, 0.329), [(0.64, 0.33), (0.3, 0.6), (0.15, 0.06)]))
        ));
        assert!(!png_chunks_are_srgb(1.0, None));
        assert!(!png_chunks_are_srgb(
            0.45455,
            Some(((0.3127, 0.329), [(0.68, 0.32), (0.265, 0.69), (0.15, 0.06)]))
        ));
    }

    #[test]
    fn gray_profile_to_srgb_is_neutral() {
        let p = ColorProfile::new_gray_with_gamma(2.2);
        let out = to_srgb_8(&p, &[0, 128, 255], 1).unwrap();
        assert_eq!(out.len(), 9);
        for px in out.chunks_exact(3) {
            assert!(px[0] == px[1] && px[1] == px[2], "gray must stay neutral: {px:?}");
        }
        assert_eq!(&out[0..3], &[0, 0, 0]);
        assert_eq!(&out[6..9], &[255, 255, 255]);
    }

    #[test]
    fn cicp_classification() {
        assert!(matches!(png_cicp(1, 13, 0, true), Cicp::Srgb));
        assert!(matches!(png_cicp(12, 13, 0, true), Cicp::Sdr(_)), "Display P3");
        assert!(matches!(png_cicp(9, 16, 0, true), Cicp::Unsupported(_)), "PQ");
        assert!(matches!(png_cicp(9, 18, 0, true), Cicp::Unsupported(_)), "HLG");
        assert!(matches!(png_cicp(1, 13, 1, true), Cicp::Unsupported(_)));
    }
}
