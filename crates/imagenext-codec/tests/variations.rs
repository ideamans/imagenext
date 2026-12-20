//! Input variations: every case is synthesized here (jpeg-encoder, png, moxcms
//! profiles), converted to lossless WebP, and compared with what a
//! color-managed viewer shows for the original. The reference is ImageMagick
//! (lcms2): `magick <file> -profile sRGB.icc` for both the input and our output.
//!
//! For the color cases a "naive" row (the profile ignored) is measured too, to
//! show the comparison would catch a mistake. Run with `--nocapture` for the
//! matrix. Cases needing ImageMagick (or the macOS CMYK profile) are skipped
//! when it is missing.

use std::path::{Path, PathBuf};
use std::process::Command;

use imagenext_codec::{
    avif::Preset, color::IccSpace, inspect, to_avif, to_webp, webp::Mode, Error, IccPolicy, Note, Options,
};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use moxcms::ColorProfile;

const W: usize = 96;
const H: usize = 64;

// ---------------------------------------------------------------------------
// Fixtures

/// Saturated hue sweep (stresses gamut handling) over a gray ramp.
fn base_rgb() -> Vec<u8> {
    let mut v = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for x in 0..W {
            if y >= H - 12 {
                let g = (x * 255 / (W - 1)) as u8;
                v.extend_from_slice(&[g, g, g]);
                continue;
            }
            let hue = x as f32 / W as f32 * 6.0;
            let val = 0.35 + 0.65 * (y as f32 / (H - 12) as f32);
            let f = hue.fract();
            let (r, g, b) = match hue as u32 {
                0 => (1.0, f, 0.0),
                1 => (1.0 - f, 1.0, 0.0),
                2 => (0.0, 1.0, f),
                3 => (0.0, 1.0 - f, 1.0),
                4 => (f, 0.0, 1.0),
                _ => (1.0, 0.0, 1.0 - f),
            };
            v.extend_from_slice(&[
                (r * val * 255.0) as u8,
                (g * val * 255.0) as u8,
                (b * val * 255.0) as u8,
            ]);
        }
    }
    v
}

fn base_gray() -> Vec<u8> {
    base_rgb()
        .chunks_exact(3)
        .map(|p| ((p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10) as u8)
        .collect()
}

/// Naive RGB -> CMYK (0 = no ink).
fn base_cmyk() -> Vec<u8> {
    base_rgb()
        .chunks_exact(3)
        .flat_map(|p| {
            let k = 255 - *p.iter().max().unwrap();
            let c = |v: u8| {
                if k == 255 {
                    0
                } else {
                    ((255 - v - k) as u32 * 255 / (255 - k) as u32) as u8
                }
            };
            [c(p[0]), c(p[1]), c(p[2]), k]
        })
        .collect()
}

fn icc(p: &ColorProfile) -> Vec<u8> {
    p.encode().unwrap()
}

fn p3() -> Vec<u8> {
    icc(&ColorProfile::new_display_p3())
}

/// A valid profile larger than one JPEG APP2 segment (padding after the tags).
fn large_p3() -> Vec<u8> {
    let mut v = p3();
    v.resize(v.len() + 70_000, 0);
    let n = (v.len() as u32).to_be_bytes();
    v[..4].copy_from_slice(&n);
    v
}

fn system_cmyk() -> Option<Vec<u8>> {
    std::fs::read("/System/Library/ColorSync/Profiles/Generic CMYK Profile.icc").ok()
}

struct Jpeg<'a> {
    color: ColorType,
    pixels: Vec<u8>,
    sampling: SamplingFactor,
    progressive: bool,
    restart: u16,
    icc: Option<&'a [u8]>,
    exif: Option<Vec<u8>>,
    app: Vec<(u8, Vec<u8>)>,
}

impl<'a> Jpeg<'a> {
    fn rgb() -> Self {
        Jpeg {
            color: ColorType::Rgb,
            pixels: base_rgb(),
            sampling: SamplingFactor::F_1_1,
            progressive: false,
            restart: 0,
            icc: None,
            exif: None,
            app: Vec::new(),
        }
    }
    fn gray() -> Self {
        Jpeg {
            color: ColorType::Luma,
            pixels: base_gray(),
            ..Jpeg::rgb()
        }
    }
    fn cmyk(ycck: bool) -> Self {
        Jpeg {
            color: if ycck { ColorType::CmykAsYcck } else { ColorType::Cmyk },
            pixels: base_cmyk(),
            ..Jpeg::rgb()
        }
    }
    fn icc(mut self, p: &'a [u8]) -> Self {
        self.icc = Some(p);
        self
    }
    fn build(self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = Encoder::new(&mut out, 95);
        e.set_sampling_factor(self.sampling);
        e.set_progressive(self.progressive);
        if self.restart > 0 {
            e.set_restart_interval(self.restart);
        }
        if let Some(p) = self.icc {
            e.add_icc_profile(p).unwrap();
        }
        if let Some(x) = &self.exif {
            e.add_exif_metadata(x).unwrap();
        }
        for (n, d) in self.app {
            e.add_app_segment(n, d).unwrap();
        }
        e.encode(&self.pixels, W as u16, H as u16, self.color).unwrap();
        out
    }
}

fn exif_orientation(o: u16) -> Vec<u8> {
    let mut v = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    v.extend_from_slice(&o.to_le_bytes());
    v.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    v
}

struct Png {
    color: png::ColorType,
    depth: png::BitDepth,
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    palette: Option<Vec<u8>>,
    trns: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
    gamma: Option<f32>,
    chrm: Option<[(f32, f32); 4]>,
    srgb: bool,
    cicp: Option<(u8, u8)>,
    exif: Option<Vec<u8>>,
}

impl Png {
    fn rgb() -> Self {
        Png {
            color: png::ColorType::Rgb,
            depth: png::BitDepth::Eight,
            pixels: base_rgb(),
            width: W,
            height: H,
            palette: None,
            trns: None,
            icc: None,
            gamma: None,
            chrm: None,
            srgb: false,
            cicp: None,
            exif: None,
        }
    }
    fn build(self) -> Vec<u8> {
        let mut info = png::Info::with_size(self.width as u32, self.height as u32);
        info.color_type = self.color;
        info.bit_depth = self.depth;
        info.palette = self.palette.map(Into::into);
        info.trns = self.trns.map(Into::into);
        info.icc_profile = self.icc.map(Into::into);
        info.exif_metadata = self.exif.map(Into::into);
        if let Some(g) = self.gamma {
            info.gama_chunk = Some(png::ScaledFloat::new(g));
            info.source_gamma = info.gama_chunk;
        }
        if let Some([w, r, g, b]) = self.chrm {
            let s = |(x, y): (f32, f32)| (png::ScaledFloat::new(x), png::ScaledFloat::new(y));
            info.chrm_chunk = Some(png::SourceChromaticities {
                white: s(w),
                red: s(r),
                green: s(g),
                blue: s(b),
            });
            info.source_chromaticities = info.chrm_chunk;
        }
        if self.srgb {
            info.srgb = Some(png::SrgbRenderingIntent::Perceptual);
        }
        let mut out = Vec::new();
        {
            let enc = png::Encoder::with_info(&mut out, info).unwrap();
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&self.pixels).unwrap();
        }
        // The png encoder cannot write cICP: insert it right after IHDR.
        if let Some((cp, tc)) = self.cicp {
            out = insert_chunk_after_ihdr(&out, b"cICP", &[cp, tc, 0, 1]);
        }
        out
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn insert_chunk_after_ihdr(png: &[u8], kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let ihdr_end = 8 + 8 + 13 + 4;
    let mut chunk = (body.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(body);
    let crc = crc32(&chunk[4..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    let mut out = png[..ihdr_end].to_vec();
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&png[ihdr_end..]);
    out
}

fn to16(v: &[u8]) -> Vec<u8> {
    v.iter().flat_map(|&b| (b as u16 * 257).to_be_bytes()).collect()
}

/// Packs 8-bit samples into `bits`-bit samples (rows padded to bytes).
fn pack_bits(samples: &[u8], width: usize, bits: u8) -> Vec<u8> {
    let per_byte = 8 / bits as usize;
    let mut out = Vec::new();
    for row in samples.chunks(width) {
        for chunk in row.chunks(per_byte) {
            let mut b = 0u8;
            for (i, s) in chunk.iter().enumerate() {
                let v = s >> (8 - bits);
                b |= v << (8 - bits as usize * (i + 1));
            }
            out.push(b);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Reference and comparison

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("inx-var-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn srgb_icc_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/srgb-test.icc")
}

fn magick() -> Option<PathBuf> {
    if std::env::var_os("INX_REF_MAGICK").is_some_and(|v| v == "none") {
        return None;
    }
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .map(|d| d.join("magick"))
            .find(|p| p.is_file())
    })
}

/// Decodes any PNG to 8-bit RGBA (independent of imagenext-codec).
fn png_rgba(data: &[u8]) -> (usize, usize, Vec<u8>) {
    let mut d = png::Decoder::new(std::io::Cursor::new(data));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    let ch = info.color_type.samples();
    let px: Vec<u8> = buf[..info.buffer_size()]
        .chunks_exact(ch)
        .flat_map(|p| match ch {
            2 => [p[0], p[0], p[0], p[1]],
            4 => [p[0], p[1], p[2], p[3]],
            _ => unreachable!(),
        })
        .collect();
    (info.width as usize, info.height as usize, px)
}

/// What a color-managed viewer shows: `magick <file> [pre] -profile sRGB` as 8-bit RGBA.
fn render(m: &Path, data: &[u8], ext: &str, pre: &[&str]) -> (usize, usize, Vec<u8>) {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let input = tmp(&format!("in-{id}.{ext}"));
    let output = tmp(&format!("out-{id}.png"));
    std::fs::write(&input, data).unwrap();
    let st = Command::new(m)
        .arg(&input)
        .args(pre)
        .arg("-profile")
        .arg(srgb_icc_path())
        .arg(format!("PNG32:{}", output.display()))
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "magick failed: {}",
        String::from_utf8_lossy(&st.stderr)
    );
    png_rgba(&std::fs::read(&output).unwrap())
}

/// Mean and max absolute difference over visible RGB samples.
fn diff(a: &(usize, usize, Vec<u8>), b: &(usize, usize, Vec<u8>)) -> (f64, u8) {
    assert_eq!((a.0, a.1), (b.0, b.1), "dimensions differ");
    let (mut sum, mut n, mut max) = (0u64, 0u64, 0u8);
    for (p, q) in a.2.chunks_exact(4).zip(b.2.chunks_exact(4)) {
        if p[3] == 0 && q[3] == 0 {
            continue;
        }
        for c in 0..4 {
            let d = p[c].abs_diff(q[c]);
            sum += d as u64;
            max = max.max(d);
        }
        n += 4;
    }
    (sum as f64 / n.max(1) as f64, max)
}

struct Matrix {
    rows: Vec<String>,
    failures: Vec<String>,
}

impl Matrix {
    fn new() -> Self {
        Matrix {
            rows: Vec::new(),
            failures: Vec::new(),
        }
    }
    fn row(&mut self, case: &str, ok: bool, detail: String) {
        self.rows
            .push(format!("{:<44} {:<5} {detail}", case, if ok { "ok" } else { "FAIL" }));
        if !ok {
            self.failures.push(format!("{case}: {detail}"));
        }
    }
    fn finish(self, title: &str) {
        println!("\n== {title}");
        for r in &self.rows {
            println!("{r}");
        }
        assert!(
            self.failures.is_empty(),
            "{} case(s) failed:\n{}",
            self.failures.len(),
            self.failures.join("\n")
        );
    }
}

fn lossless(data: &[u8], opts: &Options) -> imagenext_codec::Result<imagenext_codec::Output> {
    to_webp(data, Mode::Lossless, opts)
}

fn short(notes: &[Note]) -> String {
    notes
        .iter()
        .map(|n| match n {
            Note::IccDropped(_) => "IccDropped".to_string(),
            other => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Colour accuracy after conversion: mean <= 1.5 and max <= 12 levels of the
/// ImageMagick reference. A wrong decision (profile ignored) is >= 3 on these images.
const MEAN_MAX: f64 = 1.5;
const MAX_MAX: u8 = 12;

// ---------------------------------------------------------------------------
// Color

/// (case, input, options, expected note, profile that must be embedded).
type IccCase<'a> = (&'a str, Vec<u8>, &'a Options, Note, Option<Vec<u8>>);

#[test]
fn icc_variations() {
    let Some(m) = magick() else {
        println!("magick not found: skipped");
        return;
    };
    let keep = Options::default();
    let convert = Options {
        icc: IccPolicy::ConvertToSrgb,
        ..Options::default()
    };
    let p3 = p3();
    let large = large_p3();
    let gray18 = icc(&ColorProfile::new_gray_with_gamma(1.8));
    let srgb = icc(&ColorProfile::new_srgb());
    let cmyk = system_cmyk();
    let mut mx = Matrix::new();

    // (case, input, options, expected note, whether a profile must be embedded)
    let mut cases: Vec<IccCase> = vec![
        (
            "JPEG + sRGB ICC (keep)",
            Jpeg::rgb().icc(&srgb).build(),
            &keep,
            Note::IccKept,
            Some(srgb.clone()),
        ),
        (
            "JPEG + Display P3 ICC (keep)",
            Jpeg::rgb().icc(&p3).build(),
            &keep,
            Note::IccKept,
            Some(p3.clone()),
        ),
        (
            "JPEG + Display P3 ICC (convert)",
            Jpeg::rgb().icc(&p3).build(),
            &convert,
            Note::IccConvertedToSrgb(IccSpace::Rgb),
            None,
        ),
        (
            "JPEG + 70 KB ICC (multi-segment, keep)",
            Jpeg::rgb().icc(&large).build(),
            &keep,
            Note::IccKept,
            Some(large.clone()),
        ),
        (
            "JPEG gray + gray gamma 1.8 ICC",
            Jpeg::gray().icc(&gray18).build(),
            &keep,
            Note::IccConvertedToSrgb(IccSpace::Gray),
            None,
        ),
        (
            "PNG + Display P3 iCCP (keep)",
            Png {
                icc: Some(p3.clone()),
                ..Png::rgb()
            }
            .build(),
            &keep,
            Note::IccKept,
            Some(p3.clone()),
        ),
        (
            "PNG + Display P3 iCCP (convert)",
            Png {
                icc: Some(p3.clone()),
                ..Png::rgb()
            }
            .build(),
            &convert,
            Note::IccConvertedToSrgb(IccSpace::Rgb),
            None,
        ),
        (
            "PNG 16-bit + Display P3 iCCP (convert)",
            Png {
                icc: Some(p3.clone()),
                depth: png::BitDepth::Sixteen,
                pixels: to16(&base_rgb()),
                ..Png::rgb()
            }
            .build(),
            &convert,
            Note::IccConvertedToSrgb(IccSpace::Rgb),
            None,
        ),
        (
            "PNG gray + gray gamma 1.8 iCCP",
            Png {
                color: png::ColorType::Grayscale,
                pixels: base_gray(),
                icc: Some(gray18.clone()),
                ..Png::rgb()
            }
            .build(),
            &keep,
            Note::IccConvertedToSrgb(IccSpace::Gray),
            None,
        ),
    ];
    if let Some(c) = cmyk.as_ref() {
        cases.push((
            "JPEG CMYK (Adobe) + CMYK ICC",
            Jpeg::cmyk(false).icc(c).build(),
            &keep,
            Note::IccConvertedToSrgb(IccSpace::Cmyk),
            None,
        ));
        cases.push((
            "JPEG YCCK (Adobe) + CMYK ICC",
            Jpeg::cmyk(true).icc(c).build(),
            &keep,
            Note::IccConvertedToSrgb(IccSpace::Cmyk),
            None,
        ));
    } else {
        println!("macOS Generic CMYK profile not found: CMYK + ICC cases skipped");
    }

    for (case, input, opts, note, embedded) in cases {
        let ext = if input.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        let out = match lossless(&input, opts) {
            Ok(o) => o,
            Err(e) => {
                mx.row(case, false, format!("error: {e}"));
                continue;
            }
        };
        let want = render(&m, &input, ext, &[]);
        let got = render(&m, &out.data, "webp", &[]);
        let (mean, max) = diff(&want, &got);
        // Negative control: what a viewer shows when the profile is ignored.
        let naive = diff(&want, &render(&m, &input, ext, &["+profile", "*"]));
        let has_icc = inspect::find_riff_chunk(&out.data, b"ICCP").map(|c| c.to_vec());
        let icc_ok = has_icc == embedded;
        let ok = out.notes.contains(&note) && mean <= MEAN_MAX && max <= MAX_MAX && icc_ok;
        mx.row(
            case,
            ok,
            format!(
                "mean {mean:.2} max {max:>2} | profile ignored: mean {:.2} | icc {} | {}",
                naive.0,
                if icc_ok { "as expected" } else { "WRONG" },
                short(&out.notes)
            ),
        );
    }

    // CMYK without a profile: browsers and ImageMagick use the naive formula.
    for (case, ycck) in [
        ("JPEG CMYK (Adobe), no ICC", false),
        ("JPEG YCCK (Adobe), no ICC", true),
    ] {
        let input = Jpeg::cmyk(ycck).build();
        let out = lossless(&input, &keep).unwrap();
        let (mean, max) = diff(&render(&m, &input, "jpg", &[]), &render(&m, &out.data, "webp", &[]));
        let ok = out.notes.contains(&Note::CmykWithoutProfile) && mean <= MEAN_MAX * 2.0;
        mx.row(case, ok, format!("mean {mean:.2} max {max:>2} | {}", short(&out.notes)));
    }

    // Profiles that do not fit the pixels are ignored, as browsers do: the
    // output must equal the image decoded without any profile.
    let garbage: Vec<u8> = (0..600u32).map(|i| (i * 7) as u8).collect();
    let mismatched = [
        ("JPEG + garbage ICC", Jpeg::rgb().icc(&garbage).build()),
        ("JPEG RGB + gray ICC", Jpeg::rgb().icc(&gray18).build()),
        ("JPEG gray + RGB ICC", Jpeg::gray().icc(&p3).build()),
        (
            "PNG + garbage iCCP",
            Png {
                icc: Some(garbage.clone()),
                ..Png::rgb()
            }
            .build(),
        ),
    ];
    for (case, input) in mismatched {
        let ext = if input.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        let out = lossless(&input, &keep).unwrap();
        let want = render(&m, &input, ext, &["+profile", "*"]);
        let got = render(&m, &out.data, "webp", &[]);
        let (mean, max) = diff(&want, &got);
        let dropped = out.notes.iter().any(|n| matches!(n, Note::IccDropped(_)));
        let no_icc = inspect::find_riff_chunk(&out.data, b"ICCP").is_none();
        mx.row(
            case,
            dropped && no_icc && mean <= MEAN_MAX && max <= MAX_MAX,
            format!("mean {mean:.2} max {max:>2} | {}", short(&out.notes)),
        );
    }

    // AVIF carries the profile too (lossy, so a looser bound).
    for (case, input) in [
        ("AVIF: JPEG + Display P3 ICC (keep)", Jpeg::rgb().icc(&p3).build()),
        (
            "AVIF: PNG 16-bit + P3 iCCP (keep)",
            Png {
                icc: Some(p3.clone()),
                depth: png::BitDepth::Sixteen,
                pixels: to16(&base_rgb()),
                ..Png::rgb()
            }
            .build(),
        ),
    ] {
        let ext = if input.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        let out = to_avif(&input, Preset::Balanced, 95, &keep).unwrap();
        let (mean, max) = diff(&render(&m, &input, ext, &[]), &render(&m, &out.data, "avif", &[]));
        mx.row(
            case,
            mean <= 3.0 && out.notes.contains(&Note::IccKept),
            format!("mean {mean:.2} max {max:>2} | {}", short(&out.notes)),
        );
    }

    mx.finish("ICC profiles (lossless WebP vs ImageMagick/lcms2 rendering to sRGB)");
}

#[test]
fn png_color_chunks() {
    let mut mx = Matrix::new();
    let opts = Options::default();
    let srgb_prim = [(0.3127, 0.3290), (0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];
    let base = base_rgb();
    let decoded = |data: &[u8]| inspect::webp_rgba(data).unwrap().pixels;
    let as_rgba = |rgb: &[u8]| {
        rgb.chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect::<Vec<u8>>()
    };

    // gAMA 1.0 (linear) + sRGB primaries: the expected output is the sRGB encoding of each value.
    let srgb_oetf = |v: u8| {
        let l = v as f64 / 255.0;
        let s = if l <= 0.003_130_8 {
            12.92 * l
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    let input = Png {
        gamma: Some(1.0),
        chrm: Some(srgb_prim),
        ..Png::rgb()
    }
    .build();
    let out = lossless(&input, &opts).unwrap();
    let want: Vec<u8> = as_rgba(&base.iter().map(|&v| srgb_oetf(v)).collect::<Vec<_>>());
    let (mean, max) = diff(&(W, H, want), &(W, H, decoded(&out.data)));
    mx.row(
        "gAMA 1.0 + cHRM: applied (as Chrome)",
        out.notes.contains(&Note::PngColorChunksApplied) && mean <= 1.0 && max <= 3,
        format!("mean {mean:.2} max {max} vs formula | {}", short(&out.notes)),
    );

    let unchanged = |case: &str, png: Png, note: Option<Note>, mx: &mut Matrix| {
        let out = lossless(&png.build(), &opts).unwrap();
        let (mean, max) = diff(&(W, H, as_rgba(&base)), &(W, H, decoded(&out.data)));
        let note_ok = note.as_ref().is_none_or(|n| out.notes.contains(n));
        mx.row(
            case,
            note_ok && max == 0,
            format!("mean {mean:.2} max {max} vs pixels | {}", short(&out.notes)),
        );
    };
    unchanged(
        "gAMA 1.0 alone: not applied (as Chrome)",
        Png {
            gamma: Some(1.0),
            ..Png::rgb()
        },
        Some(Note::PngGammaIgnored(1.0)),
        &mut mx,
    );
    unchanged(
        "gAMA 0.45455 + sRGB cHRM: nothing to do",
        Png {
            gamma: Some(0.45455),
            chrm: Some(srgb_prim),
            ..Png::rgb()
        },
        None,
        &mut mx,
    );
    unchanged(
        "sRGB chunk wins over gAMA 1.0",
        Png {
            srgb: true,
            gamma: Some(1.0),
            chrm: Some(srgb_prim),
            ..Png::rgb()
        },
        None,
        &mut mx,
    );
    unchanged(
        "cICP 1/13 (sRGB)",
        Png {
            cicp: Some((1, 13)),
            ..Png::rgb()
        },
        None,
        &mut mx,
    );

    // cICP Display P3 (12/13) becomes an embedded profile equivalent to a P3 iCCP.
    let out = lossless(
        &Png {
            cicp: Some((12, 13)),
            ..Png::rgb()
        }
        .build(),
        &opts,
    )
    .unwrap();
    let icc = inspect::find_riff_chunk(&out.data, b"ICCP").map(|c| c.to_vec());
    let p3_like = icc.as_deref().map(|p| {
        let a = ColorProfile::new_from_slice(p).unwrap();
        let b = ColorProfile::new_display_p3();
        (a.red_colorant.x - b.red_colorant.x).abs() < 1e-3 && (a.green_colorant.y - b.green_colorant.y).abs() < 1e-3
    });
    mx.row(
        "cICP 12/13 (Display P3) -> ICC",
        out.notes.contains(&Note::CicpToIcc) && p3_like == Some(true),
        format!("embedded profile P3: {p3_like:?} | {}", short(&out.notes)),
    );
    for (case, tc) in [("cICP PQ (HDR) rejected", 16u8), ("cICP HLG (HDR) rejected", 18)] {
        let r = lossless(
            &Png {
                cicp: Some((9, tc)),
                ..Png::rgb()
            }
            .build(),
            &opts,
        );
        mx.row(case, matches!(r, Err(Error::Unsupported(_))), format!("{:?}", r.err()));
    }
    mx.finish("PNG gAMA / cHRM / sRGB / cICP");
}

// ---------------------------------------------------------------------------
// Orientation

#[test]
fn orientation_variations() {
    let mut mx = Matrix::new();
    let opts = Options::default();
    let p3 = p3();
    let plain = inspect::webp_rgba(&lossless(&Png::rgb().build(), &opts).unwrap().data).unwrap();
    let m = magick();
    for o in 1..=8u16 {
        // JPEG with EXIF orientation and a P3 profile: both must survive together.
        let input = Jpeg {
            exif: Some(exif_orientation(o)),
            ..Jpeg::rgb().icc(&p3)
        }
        .build();
        let out = lossless(&input, &opts).unwrap();
        let got = inspect::webp_rgba(&out.data).unwrap();
        let dims = if o >= 5 { (H, W) } else { (W, H) };
        let mut detail = format!("{}x{}", got.width, got.height);
        let mut ok = (got.width, got.height) == dims && out.notes.contains(&Note::IccKept);
        if o > 1 {
            ok &= out.notes.contains(&Note::OrientationApplied(o));
        }
        if let Some(m) = m.as_ref() {
            let want = render(m, &input, "jpg", &["-auto-orient"]);
            let (mean, max) = diff(&want, &render(m, &out.data, "webp", &[]));
            ok &= mean <= MEAN_MAX && max <= MAX_MAX;
            detail.push_str(&format!(" | vs magick -auto-orient: mean {mean:.2} max {max}"));
        }
        mx.row(
            &format!("JPEG EXIF orientation {o} + P3 ICC"),
            ok,
            format!("{detail} | {}", short(&out.notes)),
        );

        // PNG eXIf before IDAT (where browsers read it).
        let out = lossless(
            &Png {
                exif: Some(exif_orientation(o)),
                ..Png::rgb()
            }
            .build(),
            &opts,
        )
        .unwrap();
        let got = inspect::webp_rgba(&out.data).unwrap();
        let want = rotate(&plain.pixels, W, H, o);
        let ok = (got.width, got.height) == dims && got.pixels == want;
        mx.row(
            &format!("PNG eXIf orientation {o}"),
            ok,
            format!("{}x{} | {}", got.width, got.height, short(&out.notes)),
        );
    }
    mx.finish("Orientation (EXIF in JPEG, eXIf in PNG)");
}

/// Reference rotation written independently of the crate (EXIF semantics).
fn rotate(px: &[u8], w: usize, h: usize, o: u16) -> Vec<u8> {
    let (ow, oh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; px.len()];
    for oy in 0..oh {
        for ox in 0..ow {
            // Source pixel shown at (ox, oy).
            let (sx, sy) = match o {
                1 => (ox, oy),
                2 => (w - 1 - ox, oy),
                3 => (w - 1 - ox, h - 1 - oy),
                4 => (ox, h - 1 - oy),
                5 => (oy, ox),
                6 => (oy, h - 1 - ox),
                7 => (w - 1 - oy, h - 1 - ox),
                8 => (w - 1 - oy, ox),
                _ => unreachable!(),
            };
            let s = (sy * w + sx) * 4;
            let d = (oy * ow + ox) * 4;
            out[d..d + 4].copy_from_slice(&px[s..s + 4]);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Layouts and bit depths

#[test]
fn png_layouts() {
    let Some(m) = magick() else {
        println!("magick not found: skipped");
        return;
    };
    let mut mx = Matrix::new();
    let opts = Options::default();
    let rgb = base_rgb();
    let gray = base_gray();
    let rgba: Vec<u8> = rgb
        .chunks_exact(3)
        .enumerate()
        .flat_map(|(i, p)| [p[0], p[1], p[2], ((i % W) * 255 / (W - 1)) as u8])
        .collect();
    let gray_alpha: Vec<u8> = gray
        .iter()
        .enumerate()
        .flat_map(|(i, &g)| [g, ((i / W) * 255 / (H - 1)) as u8])
        .collect();
    let palette: Vec<u8> = (0..16u8)
        .flat_map(|i| [i * 16, 255 - i * 16, i.wrapping_mul(37) % 255])
        .collect();
    let indices: Vec<u8> = (0..W * H).map(|i| ((i % W) / 6) as u8).collect();
    use png::{BitDepth as D, ColorType as C};
    let cases: Vec<(&str, Png)> = vec![
        (
            "gray 1-bit",
            Png {
                color: C::Grayscale,
                depth: D::One,
                pixels: pack_bits(&gray, W, 1),
                ..Png::rgb()
            },
        ),
        (
            "gray 2-bit",
            Png {
                color: C::Grayscale,
                depth: D::Two,
                pixels: pack_bits(&gray, W, 2),
                ..Png::rgb()
            },
        ),
        (
            "gray 4-bit",
            Png {
                color: C::Grayscale,
                depth: D::Four,
                pixels: pack_bits(&gray, W, 4),
                ..Png::rgb()
            },
        ),
        (
            "gray 8-bit",
            Png {
                color: C::Grayscale,
                pixels: gray.clone(),
                ..Png::rgb()
            },
        ),
        (
            "gray 16-bit",
            Png {
                color: C::Grayscale,
                depth: D::Sixteen,
                pixels: to16(&gray),
                ..Png::rgb()
            },
        ),
        (
            "gray + tRNS",
            Png {
                color: C::Grayscale,
                pixels: gray.clone(),
                trns: Some(vec![0, gray[0]]),
                ..Png::rgb()
            },
        ),
        (
            "gray+alpha 8-bit",
            Png {
                color: C::GrayscaleAlpha,
                pixels: gray_alpha.clone(),
                ..Png::rgb()
            },
        ),
        (
            "gray+alpha 16-bit",
            Png {
                color: C::GrayscaleAlpha,
                depth: D::Sixteen,
                pixels: to16(&gray_alpha),
                ..Png::rgb()
            },
        ),
        ("RGB 8-bit", Png::rgb()),
        (
            "RGB 16-bit",
            Png {
                depth: D::Sixteen,
                pixels: to16(&rgb),
                ..Png::rgb()
            },
        ),
        (
            "RGB + tRNS",
            Png {
                trns: Some(vec![0, rgb[0], 0, rgb[1], 0, rgb[2]]),
                ..Png::rgb()
            },
        ),
        (
            "RGBA 8-bit",
            Png {
                color: C::Rgba,
                pixels: rgba.clone(),
                ..Png::rgb()
            },
        ),
        (
            "RGBA 16-bit",
            Png {
                color: C::Rgba,
                depth: D::Sixteen,
                pixels: to16(&rgba),
                ..Png::rgb()
            },
        ),
        (
            "palette 8-bit",
            Png {
                color: C::Indexed,
                pixels: indices.clone(),
                palette: Some(palette.clone()),
                ..Png::rgb()
            },
        ),
        (
            "palette 4-bit",
            Png {
                color: C::Indexed,
                depth: D::Four,
                pixels: pack_bits(&indices.iter().map(|i| i << 4).collect::<Vec<_>>(), W, 4),
                palette: Some(palette.clone()),
                ..Png::rgb()
            },
        ),
        (
            "palette + tRNS",
            Png {
                color: C::Indexed,
                pixels: indices.clone(),
                palette: Some(palette.clone()),
                trns: Some((0..16u8).map(|i| i * 17).collect()),
                ..Png::rgb()
            },
        ),
        (
            "RGBA fully transparent",
            Png {
                color: C::Rgba,
                pixels: vec![0; W * H * 4],
                ..Png::rgb()
            },
        ),
    ];
    let mut inputs: Vec<(&str, Vec<u8>)> = cases.into_iter().map(|(c, p)| (c, p.build())).collect();
    // The png encoder writes no Adam7 data: let ImageMagick interlace one.
    let src = tmp("plain.png");
    let dst = tmp("adam7.png");
    std::fs::write(&src, Png::rgb().build()).unwrap();
    assert!(Command::new(&m)
        .arg(&src)
        .arg("-interlace")
        .arg("PNG")
        .arg(&dst)
        .status()
        .unwrap()
        .success());
    inputs.push(("RGB interlaced (Adam7, by ImageMagick)", std::fs::read(&dst).unwrap()));
    for (case, input) in inputs {
        let out = match lossless(&input, &opts) {
            Ok(o) => o,
            Err(e) => {
                mx.row(case, false, format!("error: {e}"));
                continue;
            }
        };
        let want = render(&m, &input, "png", &[]);
        let got = (W, H, inspect::webp_rgba(&out.data).unwrap().pixels);
        let (mean, max) = diff(&want, &got);
        // 16-bit: ImageMagick rounds (v * 255 / 65535), cwebp/we take the high byte.
        mx.row(
            case,
            max <= 1,
            format!("mean {mean:.3} max {max} | {}", short(&out.notes)),
        );
    }
    mx.finish("PNG color types and bit depths (lossless WebP vs ImageMagick decode)");
}

#[test]
fn jpeg_structures() {
    let Some(m) = magick() else {
        println!("magick not found: skipped");
        return;
    };
    let mut mx = Matrix::new();
    let opts = Options::default();
    let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, f) in [
        ("4:4:4", SamplingFactor::F_1_1),
        ("4:2:2", SamplingFactor::F_2_1),
        ("4:2:0", SamplingFactor::F_2_2),
        ("4:4:0", SamplingFactor::F_1_2),
    ] {
        cases.push((
            format!("sampling {name}"),
            Jpeg {
                sampling: f,
                ..Jpeg::rgb()
            }
            .build(),
        ));
    }
    // zune-jpeg mis-decodes a sampling factor of 4; these must be refused, not converted.
    for (name, f) in [("4:1:1", SamplingFactor::F_4_1), ("4:1:0", SamplingFactor::F_4_2)] {
        let r = lossless(
            &Jpeg {
                sampling: f,
                ..Jpeg::rgb()
            }
            .build(),
            &opts,
        );
        mx.row(
            &format!("sampling {name} (refused)"),
            matches!(r, Err(Error::Unsupported(_))),
            format!("{:?}", r.err()),
        );
    }
    cases.push((
        "progressive".into(),
        Jpeg {
            progressive: true,
            sampling: SamplingFactor::F_2_2,
            ..Jpeg::rgb()
        }
        .build(),
    ));
    cases.push((
        "restart interval 2".into(),
        Jpeg {
            restart: 2,
            ..Jpeg::rgb()
        }
        .build(),
    ));
    cases.push(("grayscale".into(), Jpeg::gray().build()));
    let mut trailing = Jpeg::rgb().build();
    trailing.extend_from_slice(b"trailing garbage after EOI");
    cases.push(("bytes after EOI".into(), trailing));

    for (case, input) in &cases {
        let out = lossless(input, &opts).unwrap();
        let (mean, max) = diff(&render(&m, input, "jpg", &[]), &render(&m, &out.data, "webp", &[]));
        // zune-jpeg vs libjpeg: a few levels of IDCT / upsampling rounding.
        mx.row(
            case,
            mean <= 1.0 && max <= 16,
            format!("mean {mean:.2} max {max:>2} | {}", short(&out.notes)),
        );
    }

    // Ultra HDR: the gain map is dropped, the SDR base image is kept and noted.
    let xmp = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta><rdf:Description hdrgm:Version=\"1.0\"/></x:xmpmeta>".to_vec();
    let out = lossless(
        &Jpeg {
            app: vec![(1, xmp)],
            ..Jpeg::rgb()
        }
        .build(),
        &opts,
    )
    .unwrap();
    mx.row(
        "Ultra HDR (hdrgm XMP)",
        out.notes.contains(&Note::GainMapDropped),
        short(&out.notes),
    );

    // Variants written by cjpeg (libjpeg-turbo), when available: decoded correctly or refused.
    if let Some(cjpeg) =
        std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("cjpeg")).find(|p| p.is_file()))
    {
        let ppm = tmp("base.ppm");
        let mut v = format!("P6\n{W} {H}\n255\n").into_bytes();
        v.extend_from_slice(&base_rgb());
        std::fs::write(&ppm, v).unwrap();
        for (case, args) in [
            ("cjpeg -rgb (RGB, no YCbCr)", &["-rgb"][..]),
            ("cjpeg -arithmetic", &["-arithmetic"]),
            ("cjpeg -precision 12", &["-precision", "12"]),
            ("cjpeg -lossless 1", &["-lossless", "1"]),
        ] {
            let out_path = tmp(&format!("cjpeg-{}.jpg", case.len()));
            let ok = Command::new(&cjpeg)
                .args(args)
                .arg("-outfile")
                .arg(&out_path)
                .arg(&ppm)
                .status()
                .unwrap()
                .success();
            if !ok {
                mx.row(case, true, "cjpeg could not write it: skipped".into());
                continue;
            }
            let input = std::fs::read(&out_path).unwrap();
            match lossless(&input, &opts) {
                Ok(out) => {
                    let (mean, max) = diff(&render(&m, &input, "jpg", &[]), &render(&m, &out.data, "webp", &[]));
                    mx.row(
                        case,
                        mean <= 1.0 && max <= 16,
                        format!("converted: mean {mean:.2} max {max:>2}"),
                    );
                }
                // Refusing is safe: the original is served.
                Err(e) => mx.row(case, true, format!("refused (original is served): {e}")),
            }
        }
    }
    mx.finish("JPEG structures (lossless WebP vs ImageMagick/libjpeg decode)");
}
