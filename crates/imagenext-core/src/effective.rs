//! `<state_dir>/effective.toml`: the settings in effect with every default
//! filled in, written by the modules (at start-up and reload) and by PHP
//! (when `config.php` changed) for their bundled converter, and readable by
//! `imagenext-batch run --config <state_dir>/effective.toml`.
//!
//! The file is flat TOML like `batch.toml`, plus `form = "<form>"` (the form it
//! was written for). Every path is absolute. Reading it back
//! ([`read`] / [`Config::load`] with [`Form::Batch`]) gives the same
//! [`Config`]. PHP writes the same format itself; it must write `form = "php"`,
//! `root`, `cache_dir` and `state_dir` at least (the other keys take their
//! defaults). It never writes `admin_token_sha256`: that hash signs the admin
//! cookie and stays in `config.php`.

use std::path::{Path, PathBuf};

use crate::config::{Config, Form, Input, InputAvif, InputLog, InputWebp};
use crate::error::{Error, Result};
use crate::perms::{create_dir_all, write_atomic, AtomicWrite, Perms};
use crate::platform::Platform;

pub const FILE_NAME: &str = "effective.toml";

pub fn path(state_dir: &Path) -> PathBuf {
    state_dir.join(FILE_NAME)
}

/// The [`Input`] that reproduces `config` exactly.
pub fn to_input(c: &Config) -> Input {
    let mut i = Input {
        form: Some(c.form.name().to_string()),
        root: Some(c.root.clone()),
        cache_dir: Some(c.cache_dir.clone()),
        state_dir: Some(c.state_dir.clone()),
        policy: Some(c.policy),
        min_saving: Some(c.min_saving),
        extensions: Some(c.extensions.clone()),
        exclude: Some(c.exclude.clone()),
        icc: Some(c.icc),
        max_pixels: Some(c.max_pixels),
        max_frames: Some(c.max_frames),
        min_size: Some(c.min_size),
        max_size: Some(c.max_size),
        compare_inode: Some(c.compare_inode),
        records: Some(c.records),
        records_map_size_mb: Some(c.records_map_size_mb),
        records_max_readers: Some(c.records_max_readers),
        short_cache: c.short_cache,
        long_cache: c.long_cache,
        jobs: Some(c.jobs),
        min_free: Some(c.min_free),
        debug_header: Some(c.debug_header),
        group: c.group.clone(),
        file_mode: Some(c.file_mode),
        dir_mode: Some(c.dir_mode),
        webp: Some(InputWebp {
            quality: Some(c.webp.quality),
            lossless_png: Some(c.webp.lossless_png),
        }),
        avif: Some(InputAvif {
            preset: Some(c.avif.preset),
            quality: Some(c.avif.quality),
            threads: Some(c.avif.threads),
        }),
        log: Some(InputLog {
            level: Some(c.log.level),
            format: Some(c.log.format),
            file: Some(c.log.file.as_ref().map(|p| p.display().to_string()).unwrap_or_default()),
            max_size_mb: Some(c.log.max_size_mb),
            keep: Some(c.log.keep),
        }),
        ..Input::default()
    };
    if let Some(w) = &c.watch {
        i.inventory = Some(w.inventory.clone());
        i.settle = Some(w.settle);
    }
    if let Some(s) = &c.server {
        i.listen = Some(s.listen.to_string());
        if let Some(o) = &s.origin {
            i.origin = Some(o.url.clone());
            i.origin_host = Some(s.origin_host.clone());
            i.origin_timeout = Some(s.origin_timeout);
            i.error_cache = Some(s.error_cache);
            i.revalidate = Some(s.revalidate);
        }
    }
    if let Some(p) = &c.php {
        if !p.admin_token_sha256.is_empty() {
            i.admin_token_sha256 = Some(p.admin_token_sha256.clone());
        }
        i.background = Some(p.background);
        i.serve = Some(p.serve);
    }
    i
}

/// The text of the file for `config`.
pub fn render(config: &Config) -> String {
    let body = toml::to_string(&to_input(config)).expect("settings serialize");
    format!(
        "# The settings in effect for {} on {}, with every default filled in.\n\
         # Written by image/next; do not edit (change the form's own settings instead).\n\
         # imagenext-batch can maintain this cache with: imagenext-batch run --config <this file>\n\n{body}",
        config.form.name(),
        config.site
    )
}

/// Writes `<state_dir>/effective.toml` atomically (`0660`) when its content
/// differs. Returns true when the file was written.
pub fn write(config: &Config) -> Result<bool> {
    let text = render(config);
    let p = path(&config.state_dir);
    if std::fs::read_to_string(&p).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    let perms = Perms::state(config)?;
    create_dir_all(&config.state_dir, &perms)?;
    write_atomic(
        &p,
        AtomicWrite {
            bytes: text.as_bytes(),
            perms,
            modified: None,
            on_retry: None,
        },
    )?;
    Ok(true)
}

/// Reads an effective file as the batch does (any form's file).
pub fn read(path: &Path) -> Result<Config> {
    Config::load_with(Form::Batch, path, &Platform::current())
}

/// Reads an effective file and checks it names `form` (a module's converter).
pub fn read_for(form: Form, path: &Path) -> Result<Config> {
    let c = read(path)?;
    if c.form.name() != form.name() {
        return Err(Error::Config(format!(
            "{}: written for {}, not {}",
            path.display(),
            c.form.name(),
            form.name()
        )));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Os;

    #[test]
    fn round_trips_every_form() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let linux = Platform::for_os(Os::Linux);
        let st = |n: &str| base.join(n).display().to_string();
        let token = "ab".repeat(32);
        let cases = [
            (Form::Batch, format!("root = \"{}\"\nstate_dir = \"{}\"\n", st("r1"), st("s1"))),
            (
                Form::Watch,
                format!(
                    "root = \"{}\"\nstate_dir = \"{}\"\ninventory = \"4h\"\nfile_mode = \"0640\"\nshort_cache = \"5s\"\n[log]\nfile = \"x.log\"\n",
                    st("r2"),
                    st("s2")
                ),
            ),
            (
                Form::Server,
                format!("root = \"{}\"\nstate_dir = \"{}\"\nlisten = \"unix:/run/x.sock\"\n", st("r3"), st("s3")),
            ),
            (
                Form::Server,
                format!(
                    "origin = \"https://o.example\"\nroot = \"{}\"\nstate_dir = \"{}\"\ncache_dir = \"{}\"\n",
                    st("r4"),
                    st("s4"),
                    st("c4")
                ),
            ),
            (
                Form::Php,
                format!("admin_token_sha256 = \"{token}\"\nserve = \"direct\"\nstate_dir = \"{}\"\n", st("s5")),
            ),
            (Form::Php, format!("serve = \"direct\"\nstate_dir = \"{}\"\n", st("s5b"))),
            (
                Form::NginxModule,
                format!(
                    "root = \"{}\"\nstate_dir = \"{}\"\ncache_dir = \"{}\"\npolicy = \"smallest\"\nexclude = [\"a/**\"]\n[avif]\nthreads = 3\n",
                    st("r6"),
                    st("s6"),
                    st("c6")
                ),
            ),
        ];
        for (form, text) in cases {
            let c = Config::parse(form, &text, &base.join("cfg"), &linux).unwrap();
            assert!(write(&c).unwrap(), "{form:?}");
            assert!(!write(&c).unwrap(), "unchanged: not rewritten");
            let back = Config::load_with(Form::Batch, &path(&c.state_dir), &linux).unwrap();
            assert_eq!(back, c, "{form:?}:\n{}", render(&c));
            assert_eq!(back.conversion_hash(), c.conversion_hash());
        }
    }

    #[test]
    fn the_modules_converter_checks_the_form() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "root = \"{}\"\nstate_dir = \"{}\"\n",
            dir.path().join("r").display(),
            dir.path().join("s").display()
        );
        let c = Config::parse(Form::ApacheModule, &text, dir.path(), &Platform::for_os(Os::Linux)).unwrap();
        write(&c).unwrap();
        assert!(read_for(Form::NginxModule, &path(&c.state_dir)).is_err());
    }
}
