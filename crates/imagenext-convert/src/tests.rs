use super::*;
use std::ffi::OsString;
use std::fs;

use imagenext_core::log::LogLevel;
use imagenext_core::perms::Perms;
use imagenext_core::{slots, Form, Input, Platform};

fn args(a: &[&str]) -> Result<Cmd, String> {
    parse_args(a.iter().map(OsString::from))
}

fn convert(config: &str, paths: &[&str]) -> Cmd {
    Cmd::Convert {
        config: config.into(),
        paths: paths.iter().map(PathBuf::from).collect(),
    }
}

#[test]
fn command_lines() {
    assert_eq!(
        args(&["--config", "/s/e.toml", "/r/a.jpg"]),
        Ok(convert("/s/e.toml", &["/r/a.jpg"]))
    );
    assert_eq!(
        args(&["-c", "e.toml", "a.jpg", "b.png"]),
        Ok(convert("e.toml", &["a.jpg", "b.png"]))
    );
    assert_eq!(args(&["--config=e.toml", "a.jpg"]), Ok(convert("e.toml", &["a.jpg"])));
    assert_eq!(
        args(&["a.jpg", "--config", "e.toml"]),
        Ok(convert("e.toml", &["a.jpg"])),
        "options anywhere"
    );
    // After `--` everything is an original, even what looks like an option.
    assert_eq!(
        args(&["--config", "e.toml", "--", "-x.jpg", "--config", "version"]),
        Ok(convert("e.toml", &["-x.jpg", "--config", "version"]))
    );
    assert_eq!(
        args(&["--config", "e.toml", "--reset-if-stale"]),
        Ok(convert("e.toml", &[]))
    );
    assert_eq!(args(&["version"]), Ok(Cmd::Version));
    assert_eq!(args(&["-V"]), Ok(Cmd::Version));
    assert_eq!(args(&["--help"]), Ok(Cmd::Help));
    // `version` after an original is an original named "version".
    assert_eq!(
        args(&["--config", "e.toml", "a.jpg", "version"]),
        Ok(convert("e.toml", &["a.jpg", "version"]))
    );
    assert_eq!(
        args(&["-"]).unwrap_err(),
        "--config <state_dir>/effective.toml is required",
        "`-` is a path"
    );

    for (a, msg) in [
        (&["a.jpg"][..], "--config <state_dir>/effective.toml is required"),
        (&["--config"][..], "--config needs a path"),
        (&["--config", "e.toml"][..], "no original given"),
        (
            &["--config", "e.toml", "--frobnicate", "a.jpg"][..],
            "unknown option --frobnicate",
        ),
        (&[][..], "--config <state_dir>/effective.toml is required"),
    ] {
        assert_eq!(args(a).unwrap_err(), msg, "{a:?}");
    }
}

#[cfg(unix)]
#[test]
fn originals_that_are_not_utf8_are_passed_on() {
    use std::os::unix::ffi::OsStringExt;
    let odd = OsString::from_vec(vec![b'a', 0xff, b'.', b'j', b'p', b'g']);
    let cmd = parse_args(["--config".into(), "e.toml".into(), odd.clone()]).unwrap();
    assert_eq!(
        cmd,
        Cmd::Convert {
            config: "e.toml".into(),
            paths: vec![PathBuf::from(odd)]
        }
    );
}

// ---------------------------------------------------------------------------
// Converting, with a real effective.toml written as a module writes it.

/// A small RGB PNG written by hand (stored deflate blocks), so no image crate is needed.
fn png(w: u32, h: u32) -> Vec<u8> {
    fn crc(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            raw.extend_from_slice(&[(x * 7) as u8, (y * 5) as u8, ((x ^ y) * 3) as u8]);
        }
    }
    let mut z = vec![0x78, 0x01];
    for (i, block) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(last as u8);
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

struct SiteDir {
    _t: tempfile::TempDir,
    dir: PathBuf,
}

impl SiteDir {
    fn new() -> SiteDir {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().canonicalize().unwrap();
        fs::create_dir_all(dir.join("root/img")).unwrap();
        fs::write(dir.join("root/img/a.png"), png(64, 48)).unwrap();
        fs::write(dir.join("root/img/b.png"), png(32, 32)).unwrap();
        SiteDir { _t: t, dir }
    }

    /// Writes `<state>/effective.toml` for the Apache module with these settings.
    fn config(&self, pairs: &[(&str, &str)]) -> (Config, PathBuf) {
        let mut i = Input {
            root: Some(self.dir.join("root")),
            ..Default::default()
        };
        let cache = self.dir.join("cache").display().to_string();
        let state = self.dir.join("state").display().to_string();
        for (k, v) in [
            ("cache_dir", cache.as_str()),
            ("state_dir", state.as_str()),
            ("min_free", "0"),
        ]
        .iter()
        .chain(pairs)
        {
            i.set(k, v).unwrap();
        }
        let cfg = Config::from_input(Form::ApacheModule, i, &self.dir, &Platform::current()).unwrap();
        effective::write(&cfg).unwrap();
        (cfg.clone(), effective::path(&cfg.state_dir))
    }

    fn made(&self, rel: &str) -> bool {
        let v = self.dir.join("cache").join(format!("{rel}.webp"));
        v.is_file() || self.dir.join("cache").join(format!("{rel}.webp.none")).is_file()
    }
}

fn quiet() -> Logger {
    Logger::new("convert", LogLevel::Error, Default::default(), Sink::Stderr)
}

#[test]
fn converts_absolute_and_relative_originals() {
    let s = SiteDir::new();
    let (_, eff) = s.config(&[]);
    assert_eq!(run(&eff, &[s.dir.join("root/img/a.png")]), exit::OK);
    assert!(s.made("img/a.png"), "absolute path under root");
    assert_eq!(run(&eff, &[PathBuf::from("img/b.png")]), exit::OK);
    assert!(s.made("img/b.png"), "relative to root");
}

#[test]
fn paths_outside_the_root_are_skipped_not_fatal() {
    let s = SiteDir::new();
    let (_, eff) = s.config(&[]);
    let code = run(
        &eff,
        &[
            PathBuf::from("/etc/passwd"),
            PathBuf::from("../root/img/a.png"),
            PathBuf::from("img/../img/a.png"),
            s.dir.join("root/img/../img/a.png"),
            PathBuf::from(""),
            PathBuf::from("img/b.png"),
        ],
    );
    assert_eq!(code, exit::OK);
    assert!(!s.made("img/a.png"), "every way to a.png was a traversal");
    assert!(s.made("img/b.png"), "the next path is still converted");
}

#[test]
fn a_missing_original_is_not_an_error() {
    let s = SiteDir::new();
    let (_, eff) = s.config(&[]);
    assert_eq!(run(&eff, &[PathBuf::from("img/gone.png")]), exit::OK);
}

#[test]
fn config_problems_exit_2() {
    let s = SiteDir::new();
    // A missing file is an I/O error (1): the module writes it again before the next start.
    assert_eq!(
        run(&s.dir.join("nope.toml"), &[PathBuf::from("img/a.png")]),
        exit::RUNTIME
    );
    fs::write(s.dir.join("bad.toml"), "form = \"apache\"\npolicy = 7\n").unwrap();
    assert_eq!(
        run(&s.dir.join("bad.toml"), &[PathBuf::from("img/a.png")]),
        exit::CONFIG
    );
    // The state directory belongs to another cache (state.mismatch).
    let (mut cfg, eff) = s.config(&[]);
    cfg.cache_dir = s.dir.join("elsewhere");
    settings::write(&cfg).unwrap();
    assert_eq!(run(&eff, &[PathBuf::from("img/a.png")]), exit::CONFIG);
    assert!(!s.made("img/a.png"));
}

#[test]
fn busy_slots_convert_nothing_and_exit_0() {
    let s = SiteDir::new();
    let (cfg, eff) = s.config(&[("jobs", "1")]);
    let perms = Perms::state(&cfg).unwrap();
    let held = slots::acquire(
        &cfg.state_dir,
        1,
        &RelPath::parse("img/b.png").unwrap(),
        &perms,
        std::time::SystemTime::now(),
    )
    .unwrap();
    assert!(matches!(held, slots::Acquired::Slot(_)), "{held:?}");
    assert_eq!(run(&eff, &[PathBuf::from("img/a.png")]), exit::OK);
    assert!(!s.made("img/a.png"), "every slot busy");
    drop(held);
    assert_eq!(run(&eff, &[PathBuf::from("img/a.png")]), exit::OK);
    assert!(s.made("img/a.png"));
}

#[test]
fn changed_settings_reset_the_cache_first() {
    let s = SiteDir::new();
    let (_, eff) = s.config(&[("webp.quality", "80")]);
    assert_eq!(run(&eff, &[PathBuf::from("img/a.png")]), exit::OK);
    assert!(s.made("img/a.png"));
    // The quality changed: --reset-if-stale (the master at start-up) resets.
    let (cfg, eff) = s.config(&[("webp.quality", "50")]);
    assert!(settings::check(&cfg).unwrap().is_stale());
    assert_eq!(run(&eff, &[]), exit::OK);
    assert!(!s.made("img/a.png"), "variants and marks removed");
    assert!(!settings::check(&cfg).unwrap().is_stale());
    // Current: --reset-if-stale does nothing.
    assert_eq!(run(&eff, &[PathBuf::from("img/b.png")]), exit::OK);
    assert!(s.made("img/b.png"));
    assert_eq!(run(&eff, &[]), exit::OK);
    assert!(s.made("img/b.png"), "nothing reset");
}

#[test]
fn a_stale_cache_held_by_a_run_exits_3() {
    let s = SiteDir::new();
    let (_, eff) = s.config(&[("webp.quality", "80")]);
    assert_eq!(run(&eff, &[PathBuf::from("img/a.png")]), exit::OK);
    let (cfg, eff) = s.config(&[("webp.quality", "50")]);
    let held = imagenext_worker::lock_site(&cfg, &quiet()).unwrap();
    assert_eq!(run(&eff, &[PathBuf::from("img/b.png")]), exit::LOCKED);
    assert!(s.made("img/a.png"), "nothing reset while the run holds the site");
    drop(held);
    assert_eq!(run(&eff, &[PathBuf::from("img/b.png")]), exit::OK);
}
