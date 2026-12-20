//! Equivalence with the reference CLIs (cwebp, gif2webp, avifenc).
//!
//! imagenext-codec is not byte-identical with these tools (the decoders
//! differ), so each still image is encoded by both and judged by
//!   * perceptual quality against the source (SSIMULACRA2, higher is better)
//!   * file size
//!
//! GIF -> WebP is lossless on both sides, so the decoded frames must match
//! exactly.
//!
//! The reference CLIs are taken from PATH (override with INX_REF_CWEBP,
//! INX_REF_GIF2WEBP, INX_REF_AVIFENC, INX_REF_MODERNIMAGE, INX_REF_MAGICK; the
//! value `none` disables one). When a tool is missing its cases are skipped
//! with a notice. Run with `cargo test --release -- --nocapture` to
//! see the report.

use std::path::{Path, PathBuf};
use std::process::Command;

use imagenext_codec::{avif::Preset, decode_still, inspect, to_avif, to_webp, webp::Mode, Image, Options};
use ssimulacra2::{compute_frame_ssimulacra2, ColorPrimaries, Rgb, TransferCharacteristic};

// Acceptance criteria ("close to modernimage-lite"), measured 2026-11-28.
//
// Per case, to catch real regressions:
/// Our score may be lower than the reference by at most this much (SSIMULACRA2 points).
/// The largest gap seen is ~3.0: a tiny, sharp 4:2:0 JPEG with the AVIF Fast
/// preset, where avifenc copies the JPEG's YUV planes and we go through RGB.
const MAX_SCORE_DROP: f64 = 3.5;
/// Our file may be larger than the reference by at most this ratio
/// (largest seen: 1.069 with a higher score, WebP q80 of a JPEG).
const MAX_SIZE_RATIO: f64 = 1.10;
// Over the whole corpus, so small per-case slack cannot add up to a drift:
/// Mean score difference (ours - reference) must be at least this.
const MIN_MEAN_SCORE_DELTA: f64 = -0.3;
/// Total bytes (ours / reference) must be at most this.
const MAX_TOTAL_SIZE_RATIO: f64 = 1.01;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata")
}

/// A reference tool: `$ENV` if set (`none` disables it), else `name` on PATH.
fn tool(env: &str, name: &str) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(env) {
        return (p != "none" && !p.is_empty()).then(|| PathBuf::from(p));
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    })
}

fn run_ref(bin: &Path, args: &[&str], input: &Path, out_flag: &str) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("inx-eq-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(format!(
        "{}-{}.out",
        input.file_name().unwrap().to_string_lossy(),
        args.join("_").replace(['/', ' '], "")
    ));
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if out_flag.is_empty() {
        cmd.arg(input).arg(&out);
    } else {
        cmd.arg(input).arg(out_flag).arg(&out);
    }
    let status = cmd.output().ok()?;
    if !status.status.success() {
        return None;
    }
    std::fs::read(&out).ok()
}

/// Composites RGBA over mid-gray so transparent regions compare meaningfully.
fn to_rgb(width: usize, height: usize, channels: usize, px: &[u8]) -> Rgb {
    let data = px
        .chunks_exact(channels)
        .map(|p| {
            let a = if channels == 4 { p[3] as f32 / 255.0 } else { 1.0 };
            let c = |v: u8| (v as f32 / 255.0) * a + 0.5 * (1.0 - a);
            [c(p[0]), c(p[1]), c(p[2])]
        })
        .collect();
    Rgb::new(data, width, height, TransferCharacteristic::SRGB, ColorPrimaries::BT709).unwrap()
}

/// SSIMULACRA2 needs at least 8x8 pixels; smaller images score NaN (size-only comparison).
fn score(src: &Image, out: &inspect::Rgba) -> f64 {
    assert_eq!((src.width, src.height), (out.width, out.height), "dimensions differ");
    if src.width < 8 || src.height < 8 {
        return f64::NAN;
    }
    compute_frame_ssimulacra2(
        to_rgb(src.width, src.height, src.channels, &src.pixels),
        to_rgb(out.width, out.height, 4, &out.pixels),
    )
    .unwrap()
}

fn stills() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for dir in [testdata(), testdata().join("gen")] {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let ext = p
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if (ext == "jpg" || ext == "png") && !name.starts_with("orient-") && name != "exif6-real.jpg" {
                v.push(p);
            }
        }
    }
    v.sort();
    v
}

struct Report {
    rows: Vec<String>,
    failures: Vec<String>,
    deltas: Vec<f64>,
    bytes: (usize, usize),
}

impl Report {
    fn new() -> Self {
        Report {
            rows: Vec::new(),
            failures: Vec::new(),
            deltas: Vec::new(),
            bytes: (0, 0),
        }
    }
    fn compare(
        &mut self,
        case: &str,
        src: &Image,
        ours: &[u8],
        theirs: Option<&[u8]>,
        decode: fn(&[u8]) -> imagenext_codec::Result<inspect::Rgba>,
    ) {
        let s_ours = score(src, &decode(ours).unwrap());
        let Some(theirs) = theirs else {
            self.rows.push(format!(
                "{case:<46} {:>8} {s_ours:>7.2}        -        -   (no reference)",
                ours.len()
            ));
            return;
        };
        let s_ref = score(src, &decode(theirs).unwrap());
        let ratio = ours.len() as f64 / theirs.len() as f64;
        if !s_ours.is_nan() {
            self.deltas.push(s_ours - s_ref);
        }
        self.bytes.0 += ours.len();
        self.bytes.1 += theirs.len();
        let score_ok = s_ours.is_nan() || s_ours >= s_ref - MAX_SCORE_DROP;
        let ok = score_ok && ratio <= MAX_SIZE_RATIO;
        self.rows.push(format!(
            "{case:<46} {:>8} {s_ours:>7.2} {:>8} {s_ref:>7.2}  {ratio:>5.3} {}",
            ours.len(),
            theirs.len(),
            if ok { "" } else { "  <-- FAIL" }
        ));
        if !ok {
            self.failures.push(format!(
                "{case}: score {s_ours:.2} vs {s_ref:.2}, size ratio {ratio:.3}"
            ));
        }
    }
    fn finish(self, title: &str) {
        println!(
            "\n== {title}\n{:<46} {:>8} {:>7} {:>8} {:>7}  {:>5}",
            "case", "ours", "score", "ref", "score", "ratio"
        );
        for r in &self.rows {
            println!("{r}");
        }
        let mut failures = self.failures;
        if !self.deltas.is_empty() {
            let mean = self.deltas.iter().sum::<f64>() / self.deltas.len() as f64;
            let total = self.bytes.0 as f64 / self.bytes.1 as f64;
            println!(
                "-- {} compared: mean score delta {mean:+.3} (min {MIN_MEAN_SCORE_DELTA}), total size ratio {total:.4} (max {MAX_TOTAL_SIZE_RATIO})",
                self.deltas.len()
            );
            if mean < MIN_MEAN_SCORE_DELTA {
                failures.push(format!("mean score delta {mean:+.3} < {MIN_MEAN_SCORE_DELTA}"));
            }
            if total > MAX_TOTAL_SIZE_RATIO {
                failures.push(format!("total size ratio {total:.4} > {MAX_TOTAL_SIZE_RATIO}"));
            }
        }
        let this = Report {
            failures,
            ..Report::new()
        };
        assert!(
            this.failures.is_empty(),
            "{} check(s) failed:\n{}",
            this.failures.len(),
            this.failures.join("\n")
        );
    }
}

fn name(p: &Path) -> String {
    p.strip_prefix(testdata()).unwrap().to_string_lossy().to_string()
}

#[test]
fn webp_lossy_matches_cwebp() {
    let cwebp = tool("INX_REF_CWEBP", "cwebp");
    if cwebp.is_none() {
        println!("cwebp not found: comparing without reference");
    }
    let opts = Options {
        multithread: false,
        ..Options::default()
    };
    let mut report = Report::new();
    for path in stills() {
        let data = std::fs::read(&path).unwrap();
        let src = decode_still(&data, &opts.limits).unwrap();
        for q in [50.0f32, 80.0, 95.0] {
            let ours = to_webp(&data, Mode::Lossy { quality: q }, &opts).unwrap().data;
            let qs = format!("{q}");
            let theirs = cwebp
                .as_ref()
                .and_then(|b| run_ref(b, &["-quiet", "-q", &qs, "-metadata", "icc"], &path, "-o"));
            report.compare(
                &format!("{} q{q}", name(&path)),
                &src,
                &ours,
                theirs.as_deref(),
                inspect::webp_rgba,
            );
        }
    }
    report.finish("WebP lossy vs cwebp -q Q -metadata icc");
}

#[test]
fn webp_lossless_is_exact() {
    let cwebp = tool("INX_REF_CWEBP", "cwebp");
    let opts = Options {
        multithread: false,
        ..Options::default()
    };
    let mut report = Report::new();
    for path in stills() {
        let data = std::fs::read(&path).unwrap();
        let src = decode_still(&data, &opts.limits).unwrap();
        let ours = to_webp(&data, Mode::Lossless, &opts).unwrap().data;
        // Lossless: identical to the decoded source wherever a pixel is visible.
        let got = inspect::webp_rgba(&ours).unwrap();
        for (i, (s, g)) in src
            .pixels
            .chunks_exact(src.channels)
            .zip(got.pixels.chunks_exact(4))
            .enumerate()
        {
            let a = if src.channels == 4 { s[3] } else { 255 };
            assert_eq!(a, g[3], "{}: alpha differs at pixel {i}", name(&path));
            if a != 0 {
                assert_eq!(&s[..3], &g[..3], "{}: color differs at pixel {i}", name(&path));
            }
        }
        let theirs = cwebp
            .as_ref()
            .and_then(|b| run_ref(b, &["-quiet", "-lossless", "-metadata", "icc"], &path, "-o"));
        report.compare(
            &format!("{} lossless", name(&path)),
            &src,
            &ours,
            theirs.as_deref(),
            inspect::webp_rgba,
        );
    }
    report.finish("WebP lossless vs cwebp -lossless -metadata icc");
}

/// AVIF is compared with modernimage-lite (INX_REF_MODERNIMAGE, built with
/// WITH_AVIF=1: the same libavif/aom versions and settings, the real target of
/// "equivalent") when available, otherwise with avifenc from PATH.
#[test]
fn avif_matches_reference() {
    let mil = tool("INX_REF_MODERNIMAGE", "modernimage-lite");
    let avifenc = tool("INX_REF_AVIFENC", "avifenc");
    let opts = Options::default();
    let presets: [(Preset, &str, &[&str]); 3] = [
        (
            Preset::Balanced,
            "encode-balanced",
            &[
                "-s",
                "6",
                "--yuv",
                "444",
                "--cicp",
                "1/1/1",
                "--autotiling",
                "-a",
                "tune=ssimulacra2",
                "-j",
                "16",
            ],
        ),
        (
            Preset::Fast,
            "encode-fast",
            &[
                "-s",
                "9",
                "--yuv",
                "420",
                "--cicp",
                "1/13/6",
                "--tilerowslog2",
                "6",
                "--tilecolslog2",
                "6",
                "-a",
                "tune=ssimulacra2",
                "-j",
                "16",
            ],
        ),
        (
            Preset::Compact,
            "encode-compact",
            &[
                "-s",
                "0",
                "-d",
                "10",
                "--yuv",
                "444",
                "--cicp",
                "1/1/1",
                "--autotiling",
                "-a",
                "tune=ssimulacra2",
                "-j",
                "all",
            ],
        ),
    ];
    let title = match (&mil, &avifenc) {
        (Some(m), _) => format!("AVIF -q 80 vs modernimage-lite ({})", m.display()),
        (None, Some(_)) => "AVIF -q 80 vs avifenc (different libavif/aom versions)".to_string(),
        _ => "AVIF -q 80 (no reference)".to_string(),
    };
    let mut report = Report::new();
    for path in stills() {
        let data = std::fs::read(&path).unwrap();
        let src = decode_still(&data, &opts.limits).unwrap();
        for (preset, sub, args) in presets {
            // speed 0 is very slow: keep it to the small images.
            if preset == Preset::Compact && src.width * src.height > 256 * 256 {
                continue;
            }
            let ours = to_avif(&data, preset, 80, &opts).unwrap().data;
            let theirs = if let Some(m) = mil.as_ref() {
                run_ref(m, &["avif", sub, "-q", "80"], &path, "-o")
            } else if let Some(b) = avifenc.as_ref() {
                let mut a = vec!["-q", "80"];
                a.extend_from_slice(args);
                run_ref(b, &a, &path, "")
            } else {
                None
            };
            report.compare(
                &format!("{} {preset:?}", name(&path)),
                &src,
                &ours,
                theirs.as_deref(),
                inspect::avif_rgba,
            );
        }
    }
    report.finish(&title);
}

#[test]
fn gif_matches_gif2webp_exactly() {
    let gif2webp = tool("INX_REF_GIF2WEBP", "gif2webp");
    let opts = Options {
        multithread: false,
        ..Options::default()
    };
    let mut gifs: Vec<PathBuf> = [testdata(), testdata().join("gif")]
        .iter()
        .flat_map(|d| std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()))
        .filter(|p| p.extension().is_some_and(|e| e == "gif"))
        .collect();
    gifs.sort();
    for path in gifs {
        let data = std::fs::read(&path).unwrap();
        let ours = to_webp(&data, Mode::Lossless, &opts).unwrap().data;
        let a = inspect::webp_animation(&ours).unwrap();
        assert!(!a.frames.is_empty(), "{}: no frames", name(&path));
        let Some(bin) = gif2webp.as_ref() else {
            println!("{}: {} frames (gif2webp not found)", name(&path), a.frames.len());
            continue;
        };
        let theirs = run_ref(bin, &["-quiet"], &path, "-o").expect("gif2webp failed");
        let b = inspect::webp_animation(&theirs).unwrap();
        assert_eq!((a.width, a.height), (b.width, b.height), "{}: canvas", name(&path));
        assert_eq!(a.loop_count, b.loop_count, "{}: loop count", name(&path));
        assert_eq!(a.frames.len(), b.frames.len(), "{}: frame count", name(&path));
        for (i, (fa, fb)) in a.frames.iter().zip(&b.frames).enumerate() {
            assert_eq!(fa.0, fb.0, "{}: timestamp of frame {i}", name(&path));
            assert!(fa.1 == fb.1, "{}: pixels of frame {i} differ", name(&path));
        }
        println!(
            "{:<28} frames={:<3} loop={} ours={} gif2webp={} ratio={:.3}",
            name(&path),
            a.frames.len(),
            a.loop_count,
            ours.len(),
            theirs.len(),
            ours.len() as f64 / theirs.len() as f64
        );
    }
}

#[test]
fn exif_orientation_is_applied() {
    let magick = tool("INX_REF_MAGICK", "magick");
    let opts = Options::default();
    let base = decode_still(
        &std::fs::read(testdata().join("marker-80x48.jpg")).unwrap(),
        &opts.limits,
    )
    .unwrap();
    for o in 2..=8 {
        let path = testdata().join(format!("gen/orient-{o}.jpg"));
        let data = std::fs::read(&path).unwrap();
        let img = decode_still(&data, &opts.limits).unwrap();
        let swapped = o >= 5;
        assert_eq!(
            (img.width, img.height),
            if swapped {
                (base.height, base.width)
            } else {
                (base.width, base.height)
            },
            "orientation {o}: dimensions"
        );
        let out = inspect::webp_rgba(&to_webp(&data, Mode::Lossless, &opts).unwrap().data).unwrap();
        assert_eq!((out.width, out.height), (img.width, img.height));
        // Independent check: ImageMagick's -auto-orient must agree with us.
        if let Some(m) = magick.as_ref() {
            let png = std::env::temp_dir().join(format!("inx-orient-{o}-{}.png", std::process::id()));
            let ok = Command::new(m)
                .arg(&path)
                .arg("-auto-orient")
                .arg(&png)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            let want = decode_still(&std::fs::read(&png).unwrap(), &opts.limits).unwrap();
            let s = score(&want, &out);
            println!("orientation {o}: ssimulacra2 vs ImageMagick -auto-orient = {s:.2}");
            assert!(s > 85.0, "orientation {o}: does not match ImageMagick ({s:.2})");
        }
    }
}

#[test]
fn icc_profile_is_kept_and_exif_dropped() {
    let opts = Options::default();
    let icc = std::fs::read(testdata().join("srgb-test.icc")).unwrap();
    let data = std::fs::read(testdata().join("gen/icc.jpg")).unwrap();
    let webp = to_webp(&data, Mode::Lossy { quality: 80.0 }, &opts).unwrap().data;
    assert!(inspect::webp_has_icc(&webp, &icc), "ICCP chunk missing or different");
    let data = std::fs::read(testdata().join("exif6-real.jpg")).unwrap();
    let webp = to_webp(&data, Mode::Lossy { quality: 80.0 }, &opts).unwrap().data;
    assert!(
        inspect::find_riff_chunk(&webp, b"EXIF").is_none(),
        "EXIF must be dropped"
    );
    assert!(
        inspect::find_riff_chunk(&webp, b"XMP ").is_none(),
        "XMP must be dropped"
    );
}

#[test]
fn cmyk_jpeg_decodes_like_imagemagick() {
    let Some(m) = tool("INX_REF_MAGICK", "magick") else {
        println!("magick not found: skipped");
        return;
    };
    let opts = Options::default();
    let path = testdata().join("gen/cmyk.jpg");
    let ours = decode_still(&std::fs::read(&path).unwrap(), &opts.limits).unwrap();
    let png = std::env::temp_dir().join(format!("inx-cmyk-{}.png", std::process::id()));
    assert!(Command::new(m)
        .arg(&path)
        .arg("-colorspace")
        .arg("sRGB")
        .arg(&png)
        .status()
        .unwrap()
        .success());
    let want = decode_still(&std::fs::read(&png).unwrap(), &opts.limits).unwrap();
    let s = score(
        &want,
        &inspect::Rgba {
            width: ours.width,
            height: ours.height,
            pixels: rgba(&ours),
        },
    );
    println!("CMYK JPEG: ssimulacra2 vs ImageMagick = {s:.2}");
    assert!(s > 70.0, "CMYK conversion differs from ImageMagick ({s:.2})");
}

fn rgba(img: &Image) -> Vec<u8> {
    img.pixels
        .chunks_exact(img.channels)
        .flat_map(|p| [p[0], p[1], p[2], if img.channels == 4 { p[3] } else { 255 }])
        .collect()
}

/// zune-jpeg against libjpeg (through ImageMagick): how close the decoded
/// pixels are, per fixture. Differences here explain differences above.
#[test]
fn jpeg_decoder_matches_libjpeg() {
    let Some(m) = tool("INX_REF_MAGICK", "magick") else {
        println!("magick not found: skipped");
        return;
    };
    let opts = Options::default();
    println!("\n== zune-jpeg vs libjpeg (ImageMagick), SSIMULACRA2 and max channel difference");
    for path in stills()
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
    {
        if path.ends_with("gen/cmyk.jpg") {
            continue; // covered by cmyk_jpeg_decodes_like_imagemagick
        }
        let ours = decode_still(&std::fs::read(&path).unwrap(), &opts.limits).unwrap();
        let png = std::env::temp_dir().join(format!(
            "inx-dec-{}-{}.png",
            std::process::id(),
            name(&path).replace('/', "_")
        ));
        assert!(Command::new(&m)
            .arg(&path)
            .arg("-colorspace")
            .arg("sRGB")
            .arg("-type")
            .arg("TrueColor")
            .arg(&png)
            .status()
            .unwrap()
            .success());
        let want = decode_still(&std::fs::read(&png).unwrap(), &opts.limits).unwrap();
        let ours_rgba = inspect::Rgba {
            width: ours.width,
            height: ours.height,
            pixels: rgba(&ours),
        };
        let s = score(&want, &ours_rgba);
        let max_diff = rgba(&want)
            .iter()
            .zip(&ours_rgba.pixels)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        println!("{:<28} {s:>7.2}  max diff {max_diff}", name(&path));
        assert!(
            s > 90.0,
            "{}: zune-jpeg output too far from libjpeg ({s:.2})",
            name(&path)
        );
    }
}
