//! Hostile input must produce an error, never a panic, hang or crash.
//!
//! A deterministic mutation sweep over the fixtures (truncation, bit flips,
//! byte overwrites). It is not a replacement for coverage-guided fuzzing
//! (see `fuzz/`), but it runs on every `cargo test`.

use std::path::Path;
use std::time::{Duration, Instant};

use imagenext_codec::{avif::Preset, to_avif, to_webp, webp::Mode, Error, Limits, Options};

/// Small deterministic PRNG (xorshift64*), so failures are reproducible.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn fixtures() -> Vec<(String, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    let names = [
        "small-128x128.jpg",
        "nonmcu-99x97.jpg",
        "exif6-real.jpg",
        "gen/progressive.jpg",
        "gen/cmyk.jpg",
        "small-128x128.png",
        "alpha-4x4.png",
        "gen/palette-trns.png",
        "gen/rgb16.png",
        "animated-3frames.gif",
        "static-alpha.gif",
    ];
    let mut v: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|n| (n.to_string(), std::fs::read(dir.join(n)).unwrap()))
        .collect();
    v.extend(synthesized());
    v
}

/// Inputs that reach the color stage: ICC parsing (moxcms), CMYK / YCCK, cICP, eXIf, gAMA + cHRM.
fn synthesized() -> Vec<(String, Vec<u8>)> {
    let (w, h) = (48u16, 32u16);
    let rgb: Vec<u8> = (0..w as usize * h as usize)
        .flat_map(|i| [(i * 5) as u8, (i * 3) as u8, (i * 7) as u8])
        .collect();
    let p3 = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let gray = moxcms::ColorProfile::new_gray_with_gamma(1.8).encode().unwrap();
    let jpeg = |ct: jpeg_encoder::ColorType, px: &[u8], icc: &[u8]| {
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, 90);
        e.add_icc_profile(icc).unwrap();
        e.add_exif_metadata(b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0")
            .unwrap();
        e.encode(px, w, h, ct).unwrap();
        out
    };
    let cmyk: Vec<u8> = rgb
        .chunks_exact(3)
        .flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 0])
        .collect();
    let luma: Vec<u8> = rgb.chunks_exact(3).map(|p| p[1]).collect();
    let png = |icc: Option<Vec<u8>>, gamma: bool| {
        let mut info = png::Info::with_size(w as u32, h as u32);
        info.color_type = png::ColorType::Rgb;
        info.bit_depth = png::BitDepth::Eight;
        info.icc_profile = icc.map(Into::into);
        info.exif_metadata = Some(
            b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x08\0\0\0\0\0\0"
                .to_vec()
                .into(),
        );
        if gamma {
            info.gama_chunk = Some(png::ScaledFloat::new(1.0));
            let s = |x: f32, y: f32| (png::ScaledFloat::new(x), png::ScaledFloat::new(y));
            info.chrm_chunk = Some(png::SourceChromaticities {
                white: s(0.3127, 0.329),
                red: s(0.68, 0.32),
                green: s(0.265, 0.69),
                blue: s(0.15, 0.06),
            });
        }
        let mut out = Vec::new();
        {
            let mut wr = png::Encoder::with_info(&mut out, info).unwrap().write_header().unwrap();
            wr.write_image_data(&rgb).unwrap();
        }
        out
    };
    vec![
        (
            "synth: JPEG + P3 ICC + EXIF".into(),
            jpeg(jpeg_encoder::ColorType::Rgb, &rgb, &p3),
        ),
        (
            "synth: YCCK + P3 ICC (mismatch)".into(),
            jpeg(jpeg_encoder::ColorType::CmykAsYcck, &cmyk, &p3),
        ),
        (
            "synth: gray JPEG + gray ICC".into(),
            jpeg(jpeg_encoder::ColorType::Luma, &luma, &gray),
        ),
        ("synth: PNG + P3 iCCP + eXIf".into(), png(Some(p3.clone()), false)),
        ("synth: PNG gAMA + cHRM".into(), png(None, true)),
    ]
}

fn mutations(data: &[u8], rng: &mut Rng, count: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    // Truncations at evenly spaced points (headers included).
    for i in 0..count {
        out.push(data[..data.len() * i / count].to_vec());
    }
    // Random bit flips and byte overwrites, kept away from the magic bytes
    // half of the time so the decoders get past format detection.
    for i in 0..count * 3 {
        let mut m = data.to_vec();
        let edits = 1 + rng.below(8);
        for _ in 0..edits {
            let lo = if i % 2 == 0 { 8.min(m.len()) } else { 0 };
            if m.len() <= lo {
                break;
            }
            let pos = lo + rng.below(m.len() - lo);
            if rng.below(2) == 0 {
                m[pos] ^= 1 << rng.below(8);
            } else {
                m[pos] = rng.next() as u8;
            }
        }
        out.push(m);
    }
    out
}

#[test]
fn mutated_inputs_never_panic() {
    let opts = Options {
        multithread: false,
        avif_jobs: 1,
        ..Options::default()
    };
    let mut rng = Rng(0x1234_5678_9ABC_DEF0);
    let mut seen = (0usize, 0usize);
    for (name, data) in fixtures() {
        for (i, m) in mutations(&data, &mut rng, 40).iter().enumerate() {
            let start = Instant::now();
            // Both calls must return (Ok or Err). A panic fails the test.
            let w = to_webp(m, Mode::Lossy { quality: 75.0 }, &opts);
            let a = if i % 8 == 0 {
                Some(to_avif(m, Preset::Fast, 50, &opts))
            } else {
                None
            };
            let took = start.elapsed();
            assert!(took < Duration::from_secs(10), "{name} mutation {i}: took {took:?}");
            match (&w, &a) {
                (Ok(_), _) => seen.0 += 1,
                (Err(_), _) => seen.1 += 1,
            }
        }
    }
    println!("mutations: {} encoded, {} rejected", seen.0, seen.1);
}

#[test]
fn pixel_limit_rejects_large_images() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    let opts = Options {
        limits: Limits {
            max_pixels: 1000,
            ..Limits::default()
        },
        ..Options::default()
    };
    for n in ["medium-512x512.jpg", "photo-like.png", "static-512x512.gif"] {
        let data = std::fs::read(dir.join(n)).unwrap();
        let err = to_webp(&data, Mode::Lossless, &opts).unwrap_err();
        assert!(matches!(err, Error::TooLarge { .. }), "{n}: {err}");
    }
}

#[test]
fn gif_frame_limit() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    let data = std::fs::read(dir.join("animated-3frames.gif")).unwrap();
    let opts = Options {
        limits: Limits {
            max_frames: 2,
            ..Limits::default()
        },
        ..Options::default()
    };
    assert!(matches!(
        to_webp(&data, Mode::Lossless, &opts),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn gif_to_avif_is_unsupported() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    let data = std::fs::read(dir.join("animation.gif")).unwrap();
    assert!(matches!(
        to_avif(&data, Preset::Fast, 80, &Options::default()),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn webp_dimension_limit() {
    // 16384 x 1 exceeds WebP's 16383 limit; AVIF has no such limit.
    let png = {
        let mut buf = Vec::new();
        let mut enc = png::Encoder::new(&mut buf, 16384, 1);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&vec![128u8; 16384 * 3]).unwrap();
        drop(w);
        buf
    };
    assert!(matches!(
        to_webp(&png, Mode::Lossless, &Options::default()),
        Err(Error::TooLarge { .. })
    ));
    assert!(to_avif(&png, Preset::Fast, 50, &Options::default()).is_ok());
}
