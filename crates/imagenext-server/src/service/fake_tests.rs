//! `service install | uninstall` through a fake system: the plan, the
//! checks, the question, the steps and their undo, on a temporary prefix.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use imagenext_core::{exit, Platform};

use super::*;

/// Answers like a system where the test decides: root or not, what
/// commands say, which command fails. Records every command run.
#[derive(Default)]
struct Fake {
    root: bool,
    /// `cmd args…` → stdout, for commands that succeed when queried.
    answers: HashMap<String, String>,
    /// A command line (prefix) that fails when run.
    fails: Option<String>,
    ran: Mutex<Vec<String>>,
}

impl System for Fake {
    fn is_root(&self) -> bool {
        self.root
    }
    fn run(&self, cmd: &str, args: &[&str]) -> Result<(), String> {
        let line = format!("{cmd} {}", args.join(" "));
        self.ran.lock().unwrap().push(line.clone());
        match &self.fails {
            Some(f) if line.starts_with(f.as_str()) => Err(format!("{line}: failed")),
            _ => Ok(()),
        }
    }
    fn query(&self, cmd: &str, args: &[&str]) -> Option<String> {
        self.answers.get(&format!("{cmd} {}", args.join(" "))).cloned()
    }
}

struct World {
    dir: tempfile::TempDir,
    fake: Arc<Fake>,
    host: Host,
    config: PathBuf,
    user: String,
}

impl World {
    fn prefix(&self) -> &Path {
        self.dir.path()
    }
    fn file(&self, abs: &str) -> PathBuf {
        self.host.path(abs)
    }
    fn ran(&self) -> Vec<String> {
        self.fake.ran.lock().unwrap().clone()
    }
    fn opts(&self) -> Opts {
        Opts {
            config: self.config.clone(),
            user: Some(self.user.clone()),
            yes: false,
            dry_run: false,
            json: false,
        }
    }
}

fn me() -> String {
    let name = std::env::var("USER").unwrap_or_default();
    if imagenext_core::perms::lookup_user(&name).is_ok() {
        return name;
    }
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }.to_string()
}

/// A prefix holding the system directories, a valid server.toml whose
/// directories are under the prefix, and a binary.
fn world(fake: Fake) -> World {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for d in [
        "etc/systemd/system",
        "run/systemd/system",
        "usr/local/etc/rc.d",
        "etc",
        "site",
        "html",
    ] {
        std::fs::create_dir_all(p.join(d)).unwrap();
    }
    std::fs::write(p.join("etc/rc.subr"), "").unwrap();
    let config = p.join("server.toml");
    std::fs::write(
        &config,
        format!(
            "root = \"{0}/html\"\ncache_dir = \"{0}/cachedir\"\nstate_dir = \"{0}/statedir\"\n",
            p.display()
        ),
    )
    .unwrap();
    let bin = p.join("imagenext-server");
    std::fs::write(&bin, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut platform = Platform::current();
    platform.site_base = p.join("site");
    let fake = Arc::new(fake);
    let host = Host {
        sys: fake.clone(),
        prefix: p.to_path_buf(),
        platform,
        bin: Some(bin),
    };
    World {
        dir,
        fake,
        host,
        config,
        user: me(),
    }
}

fn root() -> Fake {
    Fake {
        root: true,
        ..Fake::default()
    }
}

fn change(p: Planned) -> Change {
    match p {
        Planned::Change(c) => c,
        Planned::Nothing(m) => panic!("nothing: {m}"),
        Planned::Refused(m) => panic!("refused: {m}"),
    }
}

fn yes() -> impl FnMut() -> Answer {
    || Answer::Yes
}

// ------------------------------------------------------------------ systemd

#[test]
fn systemd_install_writes_the_unit_and_reloads() {
    let w = world(root());
    let unit = w.file(systemd::UNIT);
    let c = change(systemd::plan_install(&w.opts(), &w.host));
    let texts: Vec<_> = c.steps.iter().map(|s| s.text.clone()).collect();
    assert!(
        texts.iter().any(|t| t.ends_with("imagenext-server.service (new)")),
        "{texts:?}"
    );
    assert_eq!(texts.last().unwrap(), "run systemctl daemon-reload");
    let new = c.steps.iter().find(|s| s.text.contains("(new)")).unwrap();
    assert!(new.detail.contains(&format!("User={}", w.user)), "{:?}", new.detail);
    assert_eq!(c.wont, vec!["It will not enable or start the service."]);

    let checks = (c.checks)();
    assert!(checks.iter().all(|c| c.ok), "{checks:#?}");

    let code = execute_with(systemd::plan_install(&w.opts(), &w.host), &w.opts(), &mut yes());
    assert_eq!(code, exit::OK);
    let text = std::fs::read_to_string(&unit).unwrap();
    assert!(text.starts_with(&format!("# {WRITTEN_MARKER}")));
    assert!(text.contains(&format!("User={}\n", w.user)));
    let bin = w.host.bin.as_ref().unwrap().display().to_string();
    assert!(text.contains(&format!("ExecStart={bin} --config {}\n", w.config.display())));
    assert!(text.contains(&format!(
        "ExecStartPre=+{bin} prepare --config {}\n",
        w.config.display()
    )));
    assert_eq!(std::fs::metadata(&unit).unwrap().permissions().mode() & 0o777, 0o644);
    assert_eq!(w.ran(), vec!["systemctl daemon-reload"]);
    // The prepare step created the site's directories.
    assert!(w.prefix().join("statedir").is_dir());
    assert!(w.prefix().join("cachedir").is_dir());

    // Again: nothing to do.
    match systemd::plan_install(&w.opts(), &w.host) {
        Planned::Nothing(m) => assert!(m.contains("already up to date"), "{m}"),
        _ => panic!("expected nothing"),
    }
    // Another user: the unit is replaced, the plan shows the changed lines.
    let mut o = w.opts();
    o.user = Some("root".into());
    let c = change(systemd::plan_install(&o, &w.host));
    let replace = c.steps.iter().find(|s| s.text.contains("(replace)")).unwrap();
    assert!(
        replace.detail.contains(&"+ User=root".to_string()),
        "{:?}",
        replace.detail
    );
}

#[test]
fn systemd_install_refuses_before_changing_anything() {
    // Not root.
    let w = world(Fake::default());
    let unit = w.file(systemd::UNIT);
    assert_eq!(
        execute_with(systemd::plan_install(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::NOT_CHANGED
    );
    assert!(!unit.exists());
    assert!(w.ran().is_empty());
    assert!(!w.prefix().join("statedir").exists(), "no step ran");

    // No systemd.
    let w = world(root());
    std::fs::remove_dir(w.prefix().join("run/systemd/system")).unwrap();
    let checks = (change(systemd::plan_install(&w.opts(), &w.host)).checks)();
    assert!(
        checks.iter().any(|c| !c.ok && c.text == "no systemd is running"),
        "{checks:#?}"
    );

    // A unit of the same name written by someone else.
    let w = world(root());
    let unit = w.file(systemd::UNIT);
    std::fs::write(&unit, "[Service]\nExecStart=/bin/other\n").unwrap();
    assert_eq!(
        execute_with(systemd::plan_install(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::NOT_CHANGED
    );
    assert_eq!(
        std::fs::read_to_string(&unit).unwrap(),
        "[Service]\nExecStart=/bin/other\n"
    );

    // A user that does not exist.
    let w = world(root());
    let mut o = w.opts();
    o.user = Some("no-such-user-imagenext".into());
    let checks = (change(systemd::plan_install(&o, &w.host)).checks)();
    let bad = checks.iter().find(|c| !c.ok).unwrap();
    assert_eq!(bad.text, "user no-such-user-imagenext does not exist");
    assert!(bad.hint.as_deref().unwrap().contains("--user"));

    // An invalid configuration: no prepare step, a failed check.
    let w = world(root());
    std::fs::write(&w.config, "jobs = \"many\"\n").unwrap();
    let c = change(systemd::plan_install(&w.opts(), &w.host));
    assert!(!c.steps.iter().any(|s| s.text.contains("owned by")));
    let checks = (c.checks)();
    assert!(
        checks.iter().any(|c| !c.ok && c.text.contains("is invalid")),
        "{checks:#?}"
    );

    // The package's unit is there: nothing to do.
    let w = world(root());
    std::fs::create_dir_all(w.file("/usr/lib/systemd/system")).unwrap();
    std::fs::write(w.file("/usr/lib/systemd/system/imagenext-server.service"), "x").unwrap();
    match systemd::plan_install(&w.opts(), &w.host) {
        Planned::Nothing(m) => assert!(m.contains("package already installed"), "{m}"),
        _ => panic!("expected nothing"),
    }
}

#[test]
fn the_question_dry_run_and_json() {
    let w = world(root());
    let unit = w.file(systemd::UNIT);
    let plan = || systemd::plan_install(&w.opts(), &w.host);
    assert_eq!(execute_with(plan(), &w.opts(), &mut || Answer::No), exit::NOT_CHANGED);
    assert_eq!(
        execute_with(plan(), &w.opts(), &mut || Answer::NoTerminal),
        exit::NOT_CHANGED
    );
    let mut json = w.opts();
    json.json = true;
    assert_eq!(
        execute_with(plan(), &json, &mut || Answer::NoTerminal),
        exit::NOT_CHANGED
    );
    // --dry-run and --yes never ask.
    let mut asked = false;
    let mut dry = w.opts();
    dry.dry_run = true;
    assert_eq!(
        execute_with(plan(), &dry, &mut || {
            asked = true;
            Answer::No
        }),
        exit::OK
    );
    dry.json = true;
    assert_eq!(execute_with(plan(), &dry, &mut || Answer::No), exit::OK);
    assert!(!asked);
    assert!(!unit.exists(), "nothing was written");
    assert!(w.ran().is_empty());

    let mut y = w.opts();
    y.yes = true;
    y.json = true;
    assert_eq!(execute_with(plan(), &y, &mut || panic!("asked with --yes")), exit::OK);
    assert!(unit.exists());
    // JSON with failing checks: exit 5.
    let w2 = world(Fake::default());
    let mut j = w2.opts();
    j.json = true;
    j.yes = true;
    assert_eq!(
        execute_with(systemd::plan_install(&j, &w2.host), &j, &mut yes()),
        exit::NOT_CHANGED
    );
    // Nothing / refused, also as JSON.
    assert_eq!(execute_with(Planned::Nothing("n".into()), &j, &mut yes()), exit::OK);
    assert_eq!(
        execute_with(Planned::Refused("r".into()), &j, &mut yes()),
        exit::NOT_CHANGED
    );
    assert_eq!(
        execute_with(Planned::Refused("r".into()), &w2.opts(), &mut yes()),
        exit::NOT_CHANGED
    );
}

#[test]
fn a_failing_step_undoes_the_steps_before_it() {
    let w = world(Fake {
        root: true,
        fails: Some("systemctl daemon-reload".into()),
        ..Fake::default()
    });
    let unit = w.file(systemd::UNIT);
    let code = execute_with(systemd::plan_install(&w.opts(), &w.host), &w.opts(), &mut yes());
    assert_eq!(code, exit::RUNTIME);
    assert!(!unit.exists(), "the new unit was removed again");
    assert!(!w.prefix().join("statedir").exists(), "created directories removed");
    assert!(!w.prefix().join("cachedir").exists());

    // A replaced unit is restored.
    let w = world(Fake {
        root: true,
        fails: Some("systemctl daemon-reload".into()),
        ..Fake::default()
    });
    let unit = w.file(systemd::UNIT);
    let old = format!("# {WRITTEN_MARKER}\nUser=old\n");
    std::fs::write(&unit, &old).unwrap();
    assert_eq!(
        execute_with(systemd::plan_install(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::RUNTIME
    );
    assert_eq!(std::fs::read_to_string(&unit).unwrap(), old);
}

#[test]
fn systemd_uninstall() {
    // Nothing installed.
    let w = world(root());
    assert!(matches!(
        systemd::plan_uninstall(&w.opts(), &w.host),
        Planned::Nothing(_)
    ));
    // Only the package's unit: refused.
    std::fs::create_dir_all(w.file("/lib/systemd/system")).unwrap();
    std::fs::write(w.file("/lib/systemd/system/imagenext-server.service"), "x").unwrap();
    match systemd::plan_uninstall(&w.opts(), &w.host) {
        Planned::Refused(m) => assert!(m.contains("remove the package"), "{m}"),
        _ => panic!("expected refused"),
    }
    // Someone else's unit: refused.
    let unit = w.file(systemd::UNIT);
    std::fs::write(&unit, "[Service]\n").unwrap();
    assert_eq!(
        execute_with(systemd::plan_uninstall(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::NOT_CHANGED
    );
    assert!(unit.exists());

    // Ours, running and enabled: disable --now, remove, reload.
    let mut f = root();
    f.answers
        .insert("systemctl is-active --quiet imagenext-server".into(), String::new());
    f.answers
        .insert("systemctl is-enabled --quiet imagenext-server".into(), String::new());
    let w = world(f);
    let unit = w.file(systemd::UNIT);
    std::fs::write(&unit, format!("# {WRITTEN_MARKER}\n")).unwrap();
    let c = change(systemd::plan_uninstall(&w.opts(), &w.host));
    assert_eq!(c.steps.len(), 3);
    assert!(c.wont[0].contains("leave server.toml"));
    assert_eq!(
        execute_with(systemd::plan_uninstall(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::OK
    );
    assert!(!unit.exists());
    assert_eq!(
        w.ran(),
        vec!["systemctl disable --now imagenext-server", "systemctl daemon-reload"]
    );

    // The reload fails: the unit comes back, the service is enabled and started again.
    let mut f = root();
    f.answers
        .insert("systemctl is-active --quiet imagenext-server".into(), String::new());
    f.answers
        .insert("systemctl is-enabled --quiet imagenext-server".into(), String::new());
    f.fails = Some("systemctl daemon-reload".into());
    let w = world(f);
    let unit = w.file(systemd::UNIT);
    let ours = format!("# {WRITTEN_MARKER}\n");
    std::fs::write(&unit, &ours).unwrap();
    assert_eq!(
        execute_with(systemd::plan_uninstall(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::RUNTIME
    );
    assert_eq!(std::fs::read_to_string(&unit).unwrap(), ours);
    assert_eq!(
        w.ran(),
        vec![
            "systemctl disable --now imagenext-server",
            "systemctl daemon-reload",
            "systemctl enable imagenext-server",
            "systemctl start imagenext-server",
        ]
    );

    // Not root: nothing.
    let w = world(Fake::default());
    let unit = w.file(systemd::UNIT);
    std::fs::write(&unit, format!("# {WRITTEN_MARKER}\n")).unwrap();
    assert_eq!(
        execute_with(systemd::plan_uninstall(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::NOT_CHANGED
    );
    assert!(unit.exists());
}

// --------------------------------------------------------------------- rc.d

#[test]
fn rcd_install_writes_the_script_and_sets_rc_conf() {
    let w = world(root());
    let script = w.file(rcd::SCRIPT);
    let c = change(rcd::plan_install(&w.opts(), &w.host));
    let texts: Vec<_> = c.steps.iter().map(|s| s.text.clone()).collect();
    assert!(texts.iter().any(|t| t.ends_with("imagenext_server (new)")), "{texts:?}");
    assert!(texts.contains(&"run sysrc imagenext_server_enable=YES".to_string()));
    // Not the script's defaults: both go to rc.conf.
    assert!(texts.contains(&format!("run sysrc imagenext_server_config={}", w.config.display())));
    assert!(texts.contains(&format!("run sysrc imagenext_server_user={}", w.user)));
    assert_eq!(
        execute_with(rcd::plan_install(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::OK
    );
    let text = std::fs::read_to_string(&script).unwrap();
    assert!(text.contains(WRITTEN_MARKER));
    assert!(!text.contains('@'), "every placeholder is filled");
    assert!(
        text.contains("/usr/local/etc/imagenext/server.toml"),
        "the script keeps its defaults"
    );
    assert_eq!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o777, 0o555);
    assert_eq!(
        w.ran(),
        vec![
            "sysrc imagenext_server_enable=YES".to_string(),
            format!("sysrc imagenext_server_config={}", w.config.display()),
            format!("sysrc imagenext_server_user={}", w.user),
        ]
    );

    // Installed and enabled with the same values: nothing to do.
    let mut f = root();
    f.answers
        .insert("sysrc -n imagenext_server_enable".into(), "YES".into());
    f.answers.insert(
        "sysrc -n imagenext_server_config".into(),
        w.config.display().to_string(),
    );
    f.answers
        .insert("sysrc -n imagenext_server_user".into(), w.user.clone());
    let mut host = w.host.clone();
    host.sys = Arc::new(f);
    match rcd::plan_install(&w.opts(), &host) {
        Planned::Nothing(m) => assert!(m.contains("already installed and enabled"), "{m}"),
        _ => panic!("expected nothing"),
    }
}

#[test]
fn rcd_install_undo_and_refusals() {
    // The package's script: nothing to do.
    let w = world(root());
    std::fs::write(w.file(rcd::SCRIPT), format!("# {PACKAGE_MARKER}\n")).unwrap();
    assert!(matches!(rcd::plan_install(&w.opts(), &w.host), Planned::Nothing(_)));

    // A foreign script: the check fails.
    let w = world(root());
    std::fs::write(w.file(rcd::SCRIPT), "#!/bin/sh\n").unwrap();
    let checks = (change(rcd::plan_install(&w.opts(), &w.host)).checks)();
    assert!(checks
        .iter()
        .any(|c| !c.ok && c.text.contains("was not written by image/next")));

    // No rc.subr: no rc.d.
    let w = world(root());
    std::fs::remove_file(w.prefix().join("etc/rc.subr")).unwrap();
    let checks = (change(rcd::plan_install(&w.opts(), &w.host)).checks)();
    assert!(checks.iter().any(|c| !c.ok && c.text == "no rc.d"));

    // sysrc fails on the user: the earlier values are restored (enable had none: -x; config had one).
    let mut f = root();
    f.fails = Some("sysrc imagenext_server_user=".into());
    f.answers
        .insert("sysrc -n imagenext_server_config".into(), "/old.toml".into());
    let w = world(f);
    assert_eq!(
        execute_with(rcd::plan_install(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::RUNTIME
    );
    assert!(!w.file(rcd::SCRIPT).exists());
    let ran = w.ran();
    assert_eq!(ran[ran.len() - 2], "sysrc imagenext_server_config=/old.toml");
    assert_eq!(ran[ran.len() - 1], "sysrc -x imagenext_server_enable");
}

#[test]
fn rcd_uninstall() {
    let w = world(root());
    assert!(matches!(rcd::plan_uninstall(&w.opts(), &w.host), Planned::Nothing(_)));
    let script = w.file(rcd::SCRIPT);
    std::fs::write(&script, format!("# {PACKAGE_MARKER}\n")).unwrap();
    match rcd::plan_uninstall(&w.opts(), &w.host) {
        Planned::Refused(m) => assert!(m.contains("pkg delete"), "{m}"),
        _ => panic!("expected refused"),
    }
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    assert!(matches!(rcd::plan_uninstall(&w.opts(), &w.host), Planned::Refused(_)));

    let mut f = root();
    f.answers
        .insert("service imagenext_server onestatus".into(), String::new());
    f.answers
        .insert("sysrc -n imagenext_server_enable".into(), "YES".into());
    f.answers
        .insert("sysrc -n imagenext_server_user".into(), "nginx".into());
    let w = world(f);
    let script = w.file(rcd::SCRIPT);
    std::fs::write(&script, format!("# {WRITTEN_MARKER}\n")).unwrap();
    assert_eq!(
        execute_with(rcd::plan_uninstall(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::OK
    );
    assert!(!script.exists());
    assert_eq!(
        w.ran(),
        vec![
            "service imagenext_server onestop",
            "sysrc -x imagenext_server_enable",
            "sysrc -x imagenext_server_user",
        ]
    );

    // A failing step: rc.conf and the running service are put back.
    let mut f = root();
    f.answers
        .insert("service imagenext_server onestatus".into(), String::new());
    f.answers
        .insert("sysrc -n imagenext_server_enable".into(), "YES".into());
    f.fails = Some("sysrc -x imagenext_server_enable".into());
    let w = world(f);
    let script = w.file(rcd::SCRIPT);
    std::fs::write(&script, format!("# {WRITTEN_MARKER}\n")).unwrap();
    assert_eq!(
        execute_with(rcd::plan_uninstall(&w.opts(), &w.host), &w.opts(), &mut yes()),
        exit::RUNTIME
    );
    assert!(script.exists());
    assert_eq!(
        w.ran(),
        vec![
            "service imagenext_server onestop",
            "sysrc -x imagenext_server_enable",
            "service imagenext_server onestart",
        ]
    );
}

// ------------------------------------------------------------------ helpers

#[test]
fn users_and_steps() {
    assert_eq!(prepare_user(Some("nginx")), Some("nginx".into()));
    if !imagenext_core::perms::is_root() {
        assert_eq!(prepare_user(None), None, "without root nothing is handed over");
    }
    assert!(!default_user().is_empty());
    let c = Check::fail("bad", "");
    assert!(c.hint.is_none(), "an empty hint is no hint");
    assert!(Check::from(true, "good", "bad", "h").hint.is_none());
    assert_eq!(changed_lines("a\n", "a\n"), Vec::<String>::new());
    assert_eq!(Host::real().path("/etc/x"), PathBuf::from("/etc/x"));
    assert!(run_cmd("/nonexistent-imagenext-cmd", &[])
        .unwrap_err()
        .contains("/nonexistent"));
    assert!(run_cmd("false", &[]).is_err());
    assert!(run_cmd("true", &[]).is_ok());
    assert_eq!(RealSystem.query("echo", &["hi"]).as_deref(), Some("hi"));
    assert_eq!(RealSystem.query("false", &[]), None);
}

#[test]
fn access_from_modes() {
    use super::access::{can, group_name, site_dirs_ok, Need};
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("f");
    std::fs::write(&f, "x").unwrap();
    let me = imagenext_core::perms::lookup_user(&me()).unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(can(&me, &f, Need::Read));
    assert!(can(&me, &f, Need::Write));
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert!(!can(&me, &f, Need::Write));
    assert!(can(&me, dir.path(), Need::Write));
    assert!(!can(&me, &dir.path().join("missing"), Need::Read));
    // Another user (not root) sees only the "other" bits.
    let nobody = imagenext_core::perms::lookup_user("nobody").unwrap();
    if nobody.uid != 0 {
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!can(&nobody, &f, Need::Read), "the directory cannot be entered");
        assert!(site_dirs_ok(&[dir.path().to_path_buf()], &nobody).is_err());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(site_dirs_ok(&[dir.path().to_path_buf(), dir.path().join("new")], &me).is_ok());
    assert!(!group_name(me.gid).is_empty());
    assert_eq!(group_name(4_000_000_000), "4000000000");
    assert!(super::access::groups_of(&me).contains(&me.gid));
}
