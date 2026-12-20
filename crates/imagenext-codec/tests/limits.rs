//! Limits and input formats without external tools (the `variations` and
//! `equivalence` matrices skip themselves without ImageMagick / cwebp).
//!
//! Decompression bombs: a few bytes that declare a huge image must be refused
//! from the header, quickly, before any canvas is allocated.

use std::path::Path;
use std::time::{Duration, Instant};

use imagenext_codec::decode::{decode_still, decode_still_high_depth, Format, Note};
use imagenext_codec::{avif::Preset, inspect, to_avif, to_webp, webp::Mode, Error, Limits, Options};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join(name)).unwrap()
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in bytes {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(kind);
    out.extend(data);
    let crc = crc32(&out[start..]);
    out.extend(crc.to_be_bytes());
}

/// A PNG whose header declares `w` x `h` RGB, followed by a tiny IDAT.
fn png_header_only(w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    // zlib stream of a single stored empty block.
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x01, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A GIF with a `sw` x `sh` screen and one `fw` x `fh` frame holding one pixel of data.
fn gif(sw: u16, sh: u16, fw: u16, fh: u16) -> Vec<u8> {
    let mut g = b"GIF89a".to_vec();
    g.extend(sw.to_le_bytes());
    g.extend(sh.to_le_bytes());
    g.extend([0x80, 0, 0]); // global color table of 2 entries
    g.extend([0, 0, 0, 255, 255, 255]);
    g.push(0x2C);
    g.extend([0, 0, 0, 0]);
    g.extend(fw.to_le_bytes());
    g.extend(fh.to_le_bytes());
    g.push(0);
    g.extend([0x02, 0x02, 0x44, 0x01, 0x00]); // LZW: clear, index 0, end
    g.push(0x3B);
    g
}

/// Rewrites the dimensions in the SOF segment of a JPEG.
fn jpeg_with_size(mut data: Vec<u8>, w: u16, h: u16) -> Vec<u8> {
    let mut i = 2;
    while i + 4 <= data.len() {
        assert_eq!(data[i], 0xFF);
        let marker = data[i + 1];
        let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        if matches!(marker, 0xC0..=0xC2) {
            data[i + 5..i + 7].copy_from_slice(&h.to_be_bytes());
            data[i + 7..i + 9].copy_from_slice(&w.to_be_bytes());
            return data;
        }
        i += 2 + len;
    }
    panic!("no SOF");
}

/// Every conversion of `data` is refused with `TooLarge`, quickly.
fn refused_quickly(name: &str, data: &[u8], opts: &Options) {
    let start = Instant::now();
    let w = to_webp(data, Mode::Lossy { quality: 75.0 }, opts);
    // The png and gif crates refuse sizes past their own memory limits before we see them.
    let png_limit =
        |e: &Error| matches!(e, Error::Decode(m) if m == "PNG: limits are exceeded" || m == "GIF: Out of Memory");
    assert!(
        matches!(w, Err(Error::TooLarge { .. })) || w.as_ref().is_err_and(png_limit),
        "{name}: to_webp gave {:?}",
        w.map(|o| o.data.len())
    );
    if Format::detect(data) != Some(Format::Gif) {
        let a = to_avif(data, Preset::Fast, 50, opts);
        assert!(
            matches!(a, Err(Error::TooLarge { .. })) || a.as_ref().is_err_and(png_limit),
            "{name}: to_avif gave {:?}",
            a.map(|o| o.data.len())
        );
    }
    let took = start.elapsed();
    assert!(
        took < Duration::from_secs(2),
        "{name}: {took:?}: refused from the header?"
    );
}

#[test]
fn bombs_are_refused_from_the_header() {
    let opts = Options::default();
    refused_quickly("png 65535x65535", &png_header_only(65535, 65535), &opts);
    refused_quickly("png 2^31-1 x 2^31-1", &png_header_only(0x7FFF_FFFF, 0x7FFF_FFFF), &opts);
    refused_quickly("png 1 x 50000001", &png_header_only(1, 50_000_001), &opts);
    refused_quickly(
        "jpeg 65535x65535",
        &jpeg_with_size(fixture("small-128x128.jpg"), 65535, 65535),
        &opts,
    );
    refused_quickly(
        "progressive jpeg 60000x60000",
        &jpeg_with_size(fixture("gen/progressive.jpg"), 60000, 60000),
        &opts,
    );
    refused_quickly("gif screen 65535x65535", &gif(65535, 65535, 1, 1), &opts);
    refused_quickly("gif no screen, frame 65535x65535", &gif(0, 0, 65535, 65535), &opts);
}

#[test]
fn a_huge_gif_frame_in_a_small_screen_is_not_a_bomb() {
    // gif2webp crops frames to the screen; the frame's data is missing anyway.
    let start = Instant::now();
    let r = to_webp(&gif(1, 1, 65535, 65535), Mode::Lossless, &Options::default());
    assert!(start.elapsed() < Duration::from_secs(2));
    if let Ok(o) = r {
        let a = inspect::webp_animation(&o.data).unwrap();
        assert_eq!((a.width, a.height), (1, 1));
    }
}

#[test]
fn the_pixel_limit_is_inclusive() {
    let opts = |max_pixels| Options {
        limits: Limits {
            max_pixels,
            ..Limits::default()
        },
        ..Options::default()
    };
    let png = fixture("small-128x128.png");
    assert!(to_webp(&png, Mode::Lossless, &opts(128 * 128)).is_ok());
    assert!(matches!(
        to_webp(&png, Mode::Lossless, &opts(128 * 128 - 1)),
        Err(Error::TooLarge {
            width: 128,
            height: 128,
            ..
        })
    ));
    let gif = gif(2, 2, 1, 1);
    assert!(to_webp(&gif, Mode::Lossless, &opts(4)).is_ok());
    assert!(matches!(
        to_webp(&gif, Mode::Lossless, &opts(3)),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn zero_sized_and_empty_inputs() {
    let opts = Options::default();
    for (name, data) in [
        ("png 0x10", png_header_only(0, 10)),
        ("jpeg 0x0", jpeg_with_size(fixture("small-128x128.jpg"), 0, 0)),
    ] {
        assert!(to_webp(&data, Mode::Lossless, &opts).is_err(), "{name}");
        assert!(to_avif(&data, Preset::Fast, 50, &opts).is_err(), "{name}");
    }
    assert!(matches!(to_webp(&[], Mode::Lossless, &opts), Err(Error::EmptyInput)));
    assert!(matches!(to_avif(&[], Preset::Fast, 50, &opts), Err(Error::EmptyInput)));
    assert!(to_webp(&gif(0, 0, 0, 0), Mode::Lossless, &opts).is_err());
}

#[test]
fn formats_are_detected_by_content_only() {
    assert_eq!(Format::detect(&fixture("small-128x128.jpg")), Some(Format::Jpeg));
    assert_eq!(Format::detect(&fixture("small-128x128.png")), Some(Format::Png));
    assert_eq!(Format::detect(b"GIF87a...."), Some(Format::Gif));
    assert_eq!(Format::detect(b"GIF89a"), Some(Format::Gif));
    for other in [
        &b""[..],
        b"\xFF\xD8",
        b"\x89PNG\r\n\x1a",
        b"GIF88a",
        b"RIFF\x00\x00\x00\x00WEBPVP8 ",
        b"\x00\x00\x00\x1cftypavif",
        b"<svg xmlns='http://www.w3.org/2000/svg'/>",
        b"BM",
    ] {
        assert_eq!(Format::detect(other), None, "{other:?}");
        let opts = Options::default();
        assert!(to_webp(other, Mode::Lossless, &opts).is_err(), "{other:?}");
    }
    // A WebP or an AVIF named .jpg is not converted again.
    let webp = to_webp(&fixture("small-128x128.png"), Mode::Lossless, &Options::default()).unwrap();
    assert!(to_webp(&webp.data, Mode::Lossless, &Options::default()).is_err());
}

#[test]
fn truncated_inputs_are_errors() {
    let opts = Options::default();
    for name in [
        "small-128x128.jpg",
        "gen/progressive.jpg",
        "small-128x128.png",
        "gen/rgb16.png",
        "animated-3frames.gif",
    ] {
        let data = fixture(name);
        for keep in [1, 8, 16, 33, data.len() / 4, data.len() / 2] {
            let cut = &data[..keep.min(data.len() - 1)];
            // A truncated JPEG may still decode (zune pads like libjpeg); it must never panic.
            let r = to_webp(cut, Mode::Lossy { quality: 75.0 }, &opts);
            if keep <= 33 {
                assert!(r.is_err(), "{name} cut at {keep}");
            }
        }
    }
}

#[test]
fn sixteen_bit_png_depth_per_target() {
    let data = fixture("gen/rgb16.png");
    let still = decode_still(&data, &Limits::default()).unwrap();
    assert_eq!(still.bit_depth, 8);
    assert!(still.notes.contains(&Note::DepthReduced));
    assert_eq!(still.pixels.len(), still.stride() * still.height);
    let high = decode_still_high_depth(&data, &Limits::default()).unwrap();
    assert_eq!(high.bit_depth, 16);
    assert_eq!(high.bytes_per_sample(), 2);
    assert_eq!(high.pixels.len(), high.width * high.height * high.channels * 2);
    assert!(!high.notes.contains(&Note::DepthReduced));
    // Same pixels: the high byte of each 16-bit sample.
    let hi: Vec<u8> = high
        .pixels
        .chunks_exact(2)
        .map(|s| (u16::from_ne_bytes([s[0], s[1]]) >> 8) as u8)
        .collect();
    assert_eq!(hi, still.pixels);
}

#[test]
fn orientation_swaps_the_sides() {
    let plain = decode_still(&fixture("gen/orient-2.jpg"), &Limits::default()).unwrap();
    for n in 2..=8u16 {
        let img = decode_still(&fixture(&format!("gen/orient-{n}.jpg")), &Limits::default()).unwrap();
        assert!(img.notes.contains(&Note::OrientationApplied(n)), "{n}: {:?}", img.notes);
        let swapped = n >= 5;
        let dims = if swapped {
            (plain.height, plain.width)
        } else {
            (plain.width, plain.height)
        };
        assert_eq!((img.width, img.height), dims, "orientation {n}");
    }
}

#[test]
fn cmyk_becomes_rgb_and_alpha_is_kept() {
    let cmyk = decode_still(&fixture("gen/cmyk.jpg"), &Limits::default()).unwrap();
    assert_eq!(cmyk.channels, 3);
    assert!(
        cmyk.icc.is_none(),
        "a CMYK profile is never carried over: {:?}",
        cmyk.notes
    );
    let alpha = decode_still(&fixture("alpha-4x4.png"), &Limits::default()).unwrap();
    assert_eq!(alpha.channels, 4);
    let webp = to_webp(&fixture("alpha-4x4.png"), Mode::Lossless, &Options::default()).unwrap();
    let back = inspect::webp_rgba(&webp.data).unwrap();
    assert!(back.pixels.chunks_exact(4).any(|p| p[3] < 255), "alpha survives");
    // Opaque alpha is dropped (RGB output).
    let opaque = decode_still(&fixture("small-128x128.png"), &Limits::default()).unwrap();
    assert_eq!(opaque.channels, 3);
}

#[test]
fn animated_gif_stays_animated() {
    let out = to_webp(
        &fixture("animated-3frames.gif"),
        Mode::Lossy { quality: 75.0 },
        &Options::default(),
    )
    .unwrap();
    let a = inspect::webp_animation(&out.data).unwrap();
    assert_eq!(a.frames.len(), 3);
    assert_eq!((a.width, a.height), (128, 128));
    assert!(a.frames.windows(2).all(|w| w[0].0 < w[1].0), "timestamps increase");
}

#[test]
fn errors_read_well() {
    assert_eq!(Error::EmptyInput.to_string(), "empty input");
    assert_eq!(Error::Unsupported("GIF".into()).to_string(), "unsupported: GIF");
    assert_eq!(
        Error::TooLarge {
            width: 2,
            height: 3,
            reason: "r".into()
        }
        .to_string(),
        "image too large (2x3): r"
    );
    assert_eq!(Error::Decode("d".into()).to_string(), "decode failed: d");
    assert_eq!(Error::Encode("e".into()).to_string(), "encode failed: e");
    let v = imagenext_codec::versions();
    assert!(!v.libwebp.is_empty() && !v.libavif.is_empty() && !v.aom.is_empty());
}

/// A GIF with a `sw` x `sh` screen and `frames` frames of 1x1.
fn gif_frames(sw: u16, sh: u16, frames: usize) -> Vec<u8> {
    let mut g = b"GIF89a".to_vec();
    g.extend(sw.to_le_bytes());
    g.extend(sh.to_le_bytes());
    g.extend([0x80, 0, 0]);
    g.extend([0, 0, 0, 255, 255, 255]);
    for i in 0..frames {
        g.extend([0x21, 0xF9, 0x04, 0x00, 0x02, 0x00, 0x00, 0x00]); // 20 ms
        g.push(0x2C);
        g.extend([0, 0, 0, 0, 1, 0, 1, 0]);
        g.push(0);
        // LZW: clear, index 0 or 1 (frames differ), end
        g.extend([0x02, 0x02, if i % 2 == 0 { 0x44 } else { 0x4C }, 0x01, 0x00]);
    }
    g.push(0x3B);
    g
}

#[test]
fn an_animation_is_bounded_in_all_not_only_per_frame() {
    // 100x100 screen, max_pixels 10000: 20 frames composite 20x max_pixels (the budget), 21 frames more.
    let opts = Options {
        limits: Limits {
            max_pixels: 10_000,
            max_frames: 10_000,
        },
        ..Options::default()
    };
    let ok = to_webp(&gif_frames(100, 100, 20), Mode::Lossless, &opts);
    assert!(ok.is_ok(), "{:?}", ok.map(|o| o.data.len()));
    let r = to_webp(&gif_frames(100, 100, 21), Mode::Lossless, &opts);
    assert!(
        matches!(&r, Err(Error::TooLarge { reason, .. }) if reason.contains("in all")),
        "{:?}",
        r.map(|o| o.data.len())
    );
}

fn adler32(b: &[u8]) -> u32 {
    let (mut a, mut s) = (1u32, 0u32);
    for &x in b {
        a = (a + x as u32) % 65521;
        s = (s + a) % 65521;
    }
    (s << 16) | a
}

/// zlib with stored blocks (no compression).
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = data.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        out.push(if chunks.peek().is_none() { 1 } else { 0 });
        out.extend((c.len() as u16).to_le_bytes());
        out.extend((!(c.len() as u16)).to_le_bytes());
        out.extend(c);
    }
    out.extend(adler32(data).to_be_bytes());
    out
}

#[test]
fn a_huge_icc_profile_is_refused() {
    // A 1x1 PNG with an iCCP chunk of 5 MB (an RGB profile header, then zeros).
    let mut img = Vec::new();
    {
        let mut e = png::Encoder::new(&mut img, 1, 1);
        e.set_color(png::ColorType::Rgb);
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[200, 100, 50]).unwrap();
    }
    let mut profile = vec![0u8; 5 << 20];
    let n = profile.len() as u32;
    profile[0..4].copy_from_slice(&n.to_be_bytes());
    profile[12..16].copy_from_slice(b"mntr");
    profile[16..20].copy_from_slice(b"RGB ");
    profile[20..24].copy_from_slice(b"XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    let mut iccp = b"x\0\0".to_vec();
    iccp.extend(zlib_stored(&profile));
    let ihdr_end = 8 + 8 + 13 + 4;
    let mut out = img[..ihdr_end].to_vec();
    chunk(&mut out, b"iCCP", &iccp);
    out.extend(&img[ihdr_end..]);
    let r = to_webp(&out, Mode::Lossless, &Options::default());
    assert!(
        matches!(&r, Err(Error::Unsupported(m)) if m.contains("ICC")),
        "{:?}",
        r.map(|o| o.data.len())
    );
}
