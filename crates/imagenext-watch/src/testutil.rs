//! A site in a temporary directory for the tests: a document root with a few
//! small images, `watch.toml` with the state and cache inside the directory.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use imagenext_cli::load::Loaded;
use imagenext_core::{Config, Form};

pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../imagenext-codec/testdata")
        .join(name)
}

pub struct Site {
    pub dir: tempfile::TempDir,
    pub root: PathBuf,
    pub toml: PathBuf,
}

impl Site {
    /// `img/a.jpg` and `img/b.png`, policy webp, inventory every hour, no settle.
    pub fn new(extra: &str) -> Site {
        let dir = tempfile::tempdir().unwrap();
        // Canonical: macOS's temporary directory is behind a symlink.
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("html");
        std::fs::create_dir_all(root.join("img")).unwrap();
        std::fs::copy(fixture("small-128x128.jpg"), root.join("img/a.jpg")).unwrap();
        std::fs::copy(fixture("small-128x128.png"), root.join("img/b.png")).unwrap();
        let toml = base.join("watch.toml");
        let site = Site { dir, root, toml };
        site.write_config(extra);
        site
    }

    pub fn write_config(&self, extra: &str) {
        let base = self.toml.parent().unwrap();
        let text = format!(
            "root = {root:?}\nstate_dir = {state:?}\nmin_free = \"0\"\nmin_size = \"0\"\nrecords_map_size_mb = 16\n\
             inventory = \"1h\"\nsettle = \"0\"\n{extra}\n",
            root = self.root.display().to_string(),
            state = base.join("state").display().to_string(),
        );
        let text = if extra.contains("policy") {
            text
        } else {
            text + "policy = \"webp\"\n"
        };
        std::fs::write(&self.toml, text).unwrap();
    }

    pub fn config(&self) -> Config {
        Config::load(Form::Watch, &self.toml).unwrap()
    }

    pub fn loaded(&self) -> Loaded {
        Loaded {
            config: self.config(),
            path: Some(self.toml.clone()),
            found: None,
            root_args: None,
            state_choice: None,
        }
    }
}

/// Waits up to 30 seconds for `f`.
pub fn wait_for(what: &str, f: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
