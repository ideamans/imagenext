//! Several processes read the metadata store (read-only) while the worker
//! writes, as Apache children and nginx workers do. The test binary spawns
//! itself as the readers.

use std::path::Path;
use std::process::{Command, Stdio};

use imagenext_core::{
    effective, Action, Config, Decider, Form, Format, Fs, MetaRead, MetaStore, Platform, Record, RelPath,
};
use imagenext_worker::{RunOptions, Worker};

const CHROME: &str = "image/avif,image/webp,*/*;q=0.8";
const CHILD: &str = "INX_READER_CONFIG";

/// Reader side: does nothing unless spawned by `readers_in_other_processes`.
#[test]
fn reader_child() {
    let Some(path) = std::env::var_os(CHILD) else { return };
    // The way a module's converter or imagenext-batch reads another form's settings.
    let config = effective::read(Path::new(&path)).unwrap();
    let meta = MetaStore::open_ro(&config).unwrap().expect("store exists");
    let d = Decider::new(&config, Some(&meta), &Fs);
    for _ in 0..2000 {
        match d.decide_url("/img/photo.jpg", Some(CHROME)) {
            Action::Variant {
                format: Format::Webp, ..
            } => {}
            other => panic!(
                "reader saw {other:?}; store says {:?}",
                meta.get(&RelPath::parse("img/photo.jpg").unwrap())
            ),
        }
    }
    println!("reader ok");
}

#[test]
fn readers_in_other_processes() {
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img")).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../imagenext-codec/testdata");
    std::fs::copy(fixtures.join("photo-like.jpg"), root.join("img/photo.jpg")).unwrap();
    let text =
        "root = \"html\"\ncache_dir = \"cache\"\nstate_dir = \"state\"\nrecords_map_size_mb = 1\nmin_free = \"0\"\n";
    let config = Config::parse(Form::NginxModule, text, dir.path(), &Platform::current()).unwrap();
    let w = Worker::open(config.clone()).unwrap();
    w.batch(RunOptions::default()).unwrap();

    effective::write(&config).unwrap();
    let cfg_path = effective::path(&config.state_dir);
    assert_eq!(effective::read(&cfg_path).unwrap(), config);
    let exe = std::env::current_exe().unwrap();
    let children: Vec<_> = (0..4)
        .map(|_| {
            let mut c = Command::new(&exe);
            c.args(["--exact", "reader_child", "--nocapture", "--test-threads=1"]);
            c.env(CHILD, &cfg_path);
            c.stdout(Stdio::piped()).stderr(Stdio::piped());
            c.spawn().unwrap()
        })
        .collect();

    // Keep writing while they read: enough to grow the 1 MiB map several times.
    let photo = RelPath::parse("img/photo.jpg").unwrap();
    let big = Record {
        notes: vec!["x".repeat(4000)],
        ..w.meta().unwrap().get(&photo).unwrap().unwrap()
    };
    for i in 0..1500 {
        w.meta()
            .unwrap()
            .put(&RelPath::parse(&format!("bulk/{i:05}.jpg")).unwrap(), &big)
            .unwrap();
    }

    for c in children {
        let out = c.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "reader failed:\n{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(stdout.contains("reader ok"), "child did not run the reader:\n{stdout}");
    }
}
