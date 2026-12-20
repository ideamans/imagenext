//! Loading the settings of `imagenext-batch` and `imagenext-watch`.

use std::path::{Path, PathBuf};

use imagenext_core::config::{self, Found};
use imagenext_core::prepare::{self, StateChoice};
use imagenext_core::{exit, Config, Form, Platform};

/// The settings and where they came from.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: Config,
    /// The file read, absolute (`None` with `--root`).
    pub path: Option<PathBuf>,
    pub found: Option<Found>,
    /// The `--root` / `--cache` / `--state` options used instead of a file.
    pub root_args: Option<RootArgs>,
    /// Which state directory the batch uses (after [`Loaded::choose_state`]).
    pub state_choice: Option<StateChoice>,
}

#[derive(Debug, Clone, Default)]
pub struct RootArgs {
    pub root: PathBuf,
    pub cache: Option<PathBuf>,
    pub state: Option<PathBuf>,
}

/// An error with its exit code.
#[derive(Debug)]
pub struct Failure {
    pub code: i32,
    pub message: String,
}

impl Failure {
    pub fn new(code: i32, message: impl Into<String>) -> Failure {
        Failure {
            code,
            message: message.into(),
        }
    }
}

impl From<imagenext_core::Error> for Failure {
    fn from(e: imagenext_core::Error) -> Failure {
        Failure::new(e.exit_code(), e.to_string())
    }
}

fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        config::normalize(p)
    } else {
        std::env::current_dir()
            .map(|d| config::normalize(&d.join(p)))
            .unwrap_or_else(|_| p.to_path_buf())
    }
}

/// `imagenext-batch`: `--root [--cache] [--state]`, or a file (`--config`,
/// `IMAGENEXT_CONFIG`, `/etc/imagenext/batch.toml`). Any form's
/// `effective.toml` is accepted.
pub fn batch(config: Option<&Path>, root: Option<RootArgs>, platform: &Platform) -> Result<Loaded, Failure> {
    if let Some(r) = root {
        if config.is_some() {
            return Err(Failure::new(
                exit::CONFIG,
                "--config and --root cannot be used together",
            ));
        }
        let c = Config::from_root(&r.root, r.cache.as_deref(), r.state.as_deref())?;
        return Ok(Loaded {
            config: c,
            path: None,
            found: None,
            root_args: Some(r),
            state_choice: None,
        });
    }
    let (path, found) = config::locate(Form::Batch, config, platform);
    if !path.exists() {
        let how = match found {
            Found::Option => "given with --config".to_string(),
            Found::Environment => "given in IMAGENEXT_CONFIG".to_string(),
            Found::Default => "the default".to_string(),
        };
        return Err(Failure::new(
            exit::CONFIG,
            format!(
                "no configuration file {} ({how}); write it, give one with --config <path>, or use --root <dir>",
                path.display()
            ),
        ));
    }
    let path = absolute(&path);
    let c = Config::load(Form::Batch, &path)
        .map_err(|e| Failure::new(e.exit_code(), format!("{}: {e}", path.display())))?;
    Ok(Loaded {
        config: c,
        path: Some(path),
        found: Some(found),
        root_args: None,
        state_choice: None,
    })
}

/// `imagenext-watch`: always a file.
pub fn watch(config: Option<&Path>, platform: &Platform) -> Result<Loaded, Failure> {
    let (path, found) = config::locate(Form::Watch, config, platform);
    if !path.exists() {
        let mut msg = format!(
            "no configuration file {}: imagenext-watch always reads one (write it, or give one with --config <path>)",
            path.display()
        );
        if platform.os == imagenext_core::platform::Os::FreeBsd && found == Found::Default {
            msg.push_str(&format!("; copy {}.sample to start", path.display()));
        }
        return Err(Failure::new(exit::CONFIG, msg));
    }
    let path = absolute(&path);
    let c = Config::load(Form::Watch, &path)
        .map_err(|e| Failure::new(e.exit_code(), format!("{}: {e}", path.display())))?;
    Ok(Loaded {
        config: c,
        path: Some(path),
        found: Some(found),
        root_args: None,
        state_choice: None,
    })
}

impl Loaded {
    /// The batch's state directory: the system one, or the user's fallback
    /// when it cannot be created (creates it).
    pub fn choose_state(&mut self, platform: &Platform) -> Result<(), Failure> {
        let choice = prepare::choose_batch_state(&mut self.config, platform)?;
        self.state_choice = Some(choice);
        Ok(())
    }

    /// Like [`choose_state`](Self::choose_state), but creates nothing: for
    /// `check`, `status`, `explain` and `reset`.
    pub fn plan_state(&mut self, platform: &Platform) {
        self.state_choice = Some(prepare::plan_batch_state(&mut self.config, platform));
    }

    /// The arguments that select these settings again on another command
    /// line (`--config <file>` or `--root …`).
    pub fn args(&self) -> Vec<String> {
        if let Some(p) = &self.path {
            return vec!["--config".into(), p.display().to_string()];
        }
        let mut v = Vec::new();
        if let Some(r) = &self.root_args {
            v.push("--root".into());
            v.push(absolute(&r.root).display().to_string());
            if let Some(c) = &r.cache {
                v.push("--cache".into());
                v.push(absolute(c).display().to_string());
            }
            if let Some(s) = &r.state {
                v.push("--state".into());
                v.push(absolute(s).display().to_string());
            }
        }
        v
    }

    /// `/etc/imagenext/batch.toml` or `--root /var/www/html` for messages.
    pub fn describe(&self) -> String {
        match &self.path {
            Some(p) => p.display().to_string(),
            None => self.args().join(" "),
        }
    }
}

/// The web server's user, the default user that converts: `www-data` on
/// Debian / Ubuntu, `apache` on RHEL-compatible systems, `www` on FreeBSD,
/// `LocalService` on Windows.
pub fn default_web_user(platform: &Platform) -> String {
    use imagenext_core::platform::Os;
    match platform.os {
        Os::FreeBsd => "www".into(),
        Os::Windows => "LocalService".into(),
        _ => {
            for u in ["www-data", "apache"] {
                if user_exists(u) {
                    return u.into();
                }
            }
            "www-data".into()
        }
    }
}

#[cfg(unix)]
pub fn user_exists(name: &str) -> bool {
    imagenext_core::perms::lookup_user(name).is_ok()
}

#[cfg(not(unix))]
pub fn user_exists(_name: &str) -> bool {
    true
}

/// Quotes a path for a shell or a unit file only when needed.
pub fn quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-:\\+=,@".contains(c))
    {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    }
}
