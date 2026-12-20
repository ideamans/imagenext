//! Where things go on each operating system, and the site name.
//!
//! | | Linux | FreeBSD | macOS (Homebrew) | Windows |
//! |---|---|---|---|---|
//! | configuration | `/etc/imagenext` | `/usr/local/etc/imagenext` | `<prefix>/etc/imagenext` | `%ProgramData%\imagenext` |
//! | site directories | `/var/lib/imagenext` | `/var/db/imagenext` | `<prefix>/var/imagenext` | `%ProgramData%\imagenext` |
//!
//! A [`Platform`] is a value so tests can resolve the defaults of any system.

use std::path::{Component, Path, PathBuf};

/// The operating system families image/next knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    FreeBsd,
    MacOs,
    Windows,
    /// Anything else: treated like Linux.
    Other,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(target_os = "freebsd") {
            Os::FreeBsd
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Other
        }
    }
}

/// Per-system directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub os: Os,
    /// Holds `watch.toml`, `batch.toml`, `server.toml`.
    pub config_dir: PathBuf,
    /// Holds the site directories (`<site_base>/<site>/state`, `…/cache`).
    pub site_base: PathBuf,
    /// The user's home (for the batch's fallback state directory).
    pub home: Option<PathBuf>,
    /// Windows: `%LOCALAPPDATA%` (the batch's fallback state directory).
    pub local_app_data: Option<PathBuf>,
}

impl Platform {
    /// The running system, reading `HOMEBREW_PREFIX`, `ProgramData`, `HOME` and
    /// `LOCALAPPDATA` from the environment.
    pub fn current() -> Platform {
        Platform::from_env(Os::current(), &|k| std::env::var_os(k))
    }

    /// [`Platform::current`] for `os`, reading variables from `var` instead
    /// of the process environment (tests). Empty values count as unset.
    pub fn from_env(os: Os, var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Platform {
        let env = |k: &str| var(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let mut p = Platform::for_os(os);
        match os {
            Os::MacOs => {
                let prefix = env("HOMEBREW_PREFIX").unwrap_or_else(|| {
                    if Path::new("/opt/homebrew").exists() || cfg!(target_arch = "aarch64") {
                        PathBuf::from("/opt/homebrew")
                    } else {
                        PathBuf::from("/usr/local")
                    }
                });
                p.config_dir = prefix.join("etc/imagenext");
                p.site_base = prefix.join("var/imagenext");
            }
            Os::Windows => {
                let pd = env("ProgramData").unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
                p.config_dir = pd.join("imagenext");
                p.site_base = pd.join("imagenext");
            }
            _ => {}
        }
        p.home = env("HOME").or_else(|| env("USERPROFILE"));
        p.local_app_data = env("LOCALAPPDATA");
        p
    }

    /// The documented defaults of `os`, without reading the environment.
    pub fn for_os(os: Os) -> Platform {
        let (config_dir, site_base) = match os {
            Os::Linux | Os::Other => ("/etc/imagenext", "/var/lib/imagenext"),
            Os::FreeBsd => ("/usr/local/etc/imagenext", "/var/db/imagenext"),
            Os::MacOs => ("/opt/homebrew/etc/imagenext", "/opt/homebrew/var/imagenext"),
            Os::Windows => (r"C:\ProgramData\imagenext", r"C:\ProgramData\imagenext"),
        };
        Platform {
            os,
            config_dir: PathBuf::from(config_dir),
            site_base: PathBuf::from(site_base),
            home: None,
            local_app_data: None,
        }
    }

    /// `<site_base>/<site>`
    pub fn site_dir(&self, site: &str) -> PathBuf {
        self.site_base.join(site)
    }

    /// Where `imagenext-batch` keeps the state when it cannot create the
    /// system one: `~/.local/state/imagenext/<site>/state` (Windows:
    /// `%LOCALAPPDATA%\imagenext\<site>\state`).
    pub fn user_state_dir(&self, site: &str) -> Option<PathBuf> {
        if self.os == Os::Windows {
            if let Some(l) = &self.local_app_data {
                return Some(l.join("imagenext").join(site).join("state"));
            }
        }
        self.home
            .as_ref()
            .map(|h| h.join(".local/state/imagenext").join(site).join("state"))
    }
}

/// The `User=` a systemd unit runs as, from the unit file and its drop-ins
/// (`systemctl edit`), the last one winning, as systemd reads them. `None`
/// when the unit is not installed or sets no user. `etc_root` is `/` except
/// in tests.
pub fn systemd_unit_user(unit: &str, etc_root: &Path) -> Option<String> {
    let j = |p: &str| etc_root.join(p.trim_start_matches('/'));
    let main = [
        "/etc/systemd/system",
        "/run/systemd/system",
        "/usr/lib/systemd/system",
        "/lib/systemd/system",
    ]
    .iter()
    .map(|d| j(d).join(unit))
    .find(|p| p.is_file())?;
    let mut files = vec![main];
    let mut drop_ins: Vec<PathBuf> = Vec::new();
    for d in [
        "/usr/lib/systemd/system",
        "/lib/systemd/system",
        "/run/systemd/system",
        "/etc/systemd/system",
    ] {
        if let Ok(rd) = std::fs::read_dir(j(d).join(format!("{unit}.d"))) {
            drop_ins.extend(
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "conf")),
            );
        }
    }
    // systemd orders drop-ins by file name across the directories.
    drop_ins.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    files.extend(drop_ins);
    let mut user = None;
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        let mut in_service = false;
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_service = l == "[Service]";
            } else if in_service {
                if let Some(v) = l.strip_prefix("User=") {
                    let v = v.trim();
                    user = (!v.is_empty()).then(|| v.to_string());
                }
            }
        }
    }
    user
}

/// The site name of a document root: its path with the separators replaced
/// by `-` (`/var/www/html` -> `var-www-html`, `C:\inetpub\wwwroot` ->
/// `C-inetpub-wwwroot`). Characters that cannot appear in a file name on
/// Windows become `_`. The file system root is `root`.
pub fn site_name(root: &Path) -> String {
    let mut parts = Vec::new();
    for c in root.components() {
        match c {
            Component::Prefix(p) => {
                let s = p.as_os_str().to_string_lossy().replace([':', '\\', '?', '.'], "");
                if !s.is_empty() {
                    parts.push(s);
                }
            }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::RootDir | Component::CurDir | Component::ParentDir => {}
        }
    }
    let name = clean(&parts.join("-"));
    if name.is_empty() {
        "root".into()
    } else {
        name
    }
}

/// The site name in proxy mode: the origin's host, with `-<port>` when a port
/// is given (`origin.example.com`, `origin.example.com-8080`).
pub fn site_name_for_origin(host: &str, port: Option<u16>) -> String {
    let h = clean(&host.to_ascii_lowercase().replace([':', '[', ']'], "-"));
    match port {
        Some(p) => format!("{h}-{p}"),
        None => h,
    }
}

fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || ['<', '>', ':', '"', '/', '\\', '|', '?', '*'].contains(&c) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_names() {
        assert_eq!(site_name(Path::new("/var/www/html")), "var-www-html");
        assert_eq!(site_name(Path::new("/var/www/html/")), "var-www-html");
        assert_eq!(site_name(Path::new("/srv/my site")), "srv-my site");
        assert_eq!(site_name(Path::new("/")), "root");
        assert_eq!(site_name_for_origin("Origin.Example.com", None), "origin.example.com");
        assert_eq!(
            site_name_for_origin("origin.example.com", Some(8080)),
            "origin.example.com-8080"
        );
        #[cfg(windows)]
        assert_eq!(site_name(Path::new(r"C:\inetpub\wwwroot")), "C-inetpub-wwwroot");
    }

    #[test]
    fn unit_user_with_drop_ins() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        assert_eq!(systemd_unit_user("x.service", r), None);
        std::fs::create_dir_all(r.join("usr/lib/systemd/system")).unwrap();
        std::fs::write(
            r.join("usr/lib/systemd/system/x.service"),
            "[Unit]\nUser=no\n[Service]\nUser=apache\nGroup=apache\n",
        )
        .unwrap();
        assert_eq!(systemd_unit_user("x.service", r).as_deref(), Some("apache"));
        std::fs::create_dir_all(r.join("etc/systemd/system/x.service.d")).unwrap();
        std::fs::write(
            r.join("etc/systemd/system/x.service.d/override.conf"),
            "### Edits below\n[Service]\nUser=nginx\n",
        )
        .unwrap();
        assert_eq!(systemd_unit_user("x.service", r).as_deref(), Some("nginx"));
    }

    #[test]
    fn per_os() {
        assert_eq!(
            Platform::for_os(Os::Linux).site_dir("x"),
            Path::new("/var/lib/imagenext/x")
        );
        assert_eq!(Platform::for_os(Os::FreeBsd).site_base, Path::new("/var/db/imagenext"));
        assert_eq!(
            Platform::for_os(Os::FreeBsd).config_dir,
            Path::new("/usr/local/etc/imagenext")
        );
        let mut p = Platform::for_os(Os::Linux);
        p.home = Some("/home/deploy".into());
        assert_eq!(
            p.user_state_dir("var-www-html").unwrap(),
            Path::new("/home/deploy/.local/state/imagenext/var-www-html/state")
        );
    }

    #[test]
    fn environment_overrides() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| std::ffi::OsString::from(*v))
            }
        };
        let mac = Platform::from_env(
            Os::MacOs,
            &vars(&[("HOMEBREW_PREFIX", "/usr/local"), ("HOME", "/Users/u")]),
        );
        assert_eq!(mac.config_dir, Path::new("/usr/local/etc/imagenext"));
        assert_eq!(mac.site_base, Path::new("/usr/local/var/imagenext"));
        assert_eq!(
            mac.user_state_dir("s"),
            Some(PathBuf::from("/Users/u/.local/state/imagenext/s/state"))
        );
        let win = Platform::from_env(
            Os::Windows,
            &vars(&[
                ("ProgramData", r"D:\Data"),
                ("USERPROFILE", r"C:\Users\u"),
                ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
            ]),
        );
        assert_eq!(win.config_dir, Path::new(r"D:\Data").join("imagenext"));
        assert_eq!(win.site_base, win.config_dir);
        assert_eq!(
            win.home,
            Some(PathBuf::from(r"C:\Users\u")),
            "USERPROFILE when HOME is unset"
        );
        assert_eq!(
            win.user_state_dir("s"),
            Some(
                Path::new(r"C:\Users\u\AppData\Local")
                    .join("imagenext")
                    .join("s")
                    .join("state")
            )
        );
        // Unset or empty: the documented defaults; no home, no fallback.
        let bare = Platform::from_env(Os::Windows, &vars(&[("ProgramData", ""), ("HOME", "")]));
        assert_eq!(bare.config_dir, Path::new(r"C:\ProgramData").join("imagenext"));
        assert_eq!((bare.home.clone(), bare.user_state_dir("s")), (None, None));
        let linux = Platform::from_env(Os::Linux, &vars(&[("HOMEBREW_PREFIX", "/x"), ("ProgramData", "/y")]));
        assert_eq!(
            Platform {
                home: None,
                local_app_data: None,
                ..linux
            },
            Platform::for_os(Os::Linux),
            "Linux reads only HOME"
        );
        assert_eq!(Platform::for_os(Os::Other).site_base, Path::new("/var/lib/imagenext"));
    }
}
