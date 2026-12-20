use super::*;

use std::ffi::CString;
use std::fs;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ngx-spawn-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// Waits for the detached child's report (it outlives our wait on purpose).
fn wait_for(p: &std::path::Path) -> String {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(s) = fs::read_to_string(p) {
            if s.ends_with("done\n") {
                return s;
            }
        }
        assert!(Instant::now() < end, "no report from the converter at {}", p.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn field<'a>(report: &'a str, key: &str) -> &'a str {
    report
        .lines()
        .find_map(|l| l.strip_prefix(&format!("{key}=")))
        .unwrap_or_else(|| panic!("{key} missing in {report}"))
}

#[test]
fn the_converter_runs_detached_with_clean_descriptors() {
    let d = tmp("detached");
    let report = d.join("report");
    let errlog = fs::File::create(d.join("error.log")).unwrap();
    // A descriptor nginx would hold (a listening socket): must not reach the converter.
    let (keep_r, keep_w) = {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    };
    let script = format!(
        r#"out=$1; {{
echo "pid=$$"; echo "ppid=$PPID"; echo "home=${{HOME-unset}}"; echo "path=$PATH";
if (: <&{keep_r}) 2>/dev/null; then echo "inherited=yes"; else echo "inherited=no"; fi;
echo "stdin=$(head -c 1 | wc -c | tr -d ' ')";
echo "group=$(ps -o pgid= -p $$ 2>/dev/null | tr -d ' ')";
echo "nice=$(ps -o nice= -p $$ 2>/dev/null | tr -d ' ')";
echo "to the error log" >&2; echo "stdout is gone";
}} > "$out.tmp" 2>&1; echo "to the error log" >&2; echo done >> "$out.tmp"; mv "$out.tmp" "$out""#
    );
    let sh = CString::new("/bin/sh").unwrap();
    let c = CString::new("-c").unwrap();
    let s = CString::new(script).unwrap();
    let zero = CString::new("sh").unwrap();
    let out = CString::new(report.display().to_string()).unwrap();
    spawn_detached(&sh, &[sh.as_c_str(), &c, &s, &zero, &out], errlog.as_raw_fd()).unwrap();

    // The intermediate child was reaped: nothing is left to wait for.
    let mut status = 0;
    let w = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
    assert_eq!(w, -1, "no zombie, no child of ours");

    let r = wait_for(&report);
    let me = std::process::id().to_string();
    assert_ne!(field(&r, "ppid"), me, "not our child: {r}");
    assert_eq!(field(&r, "home"), "unset", "the environment is PATH only");
    assert!(field(&r, "path").contains("/usr/bin"));
    assert_eq!(field(&r, "inherited"), "no", "descriptors from 3 up are closed");
    assert_eq!(field(&r, "stdin"), "0", "stdin is /dev/null");
    let group = field(&r, "group");
    if !group.is_empty() {
        assert_eq!(group, field(&r, "pid"), "setsid: its own session and group");
    }
    let nice = field(&r, "nice");
    if !nice.is_empty() {
        assert!(nice.parse::<i32>().unwrap() >= 10, "nice {nice}");
    }
    let end = Instant::now() + Duration::from_secs(5);
    while !fs::read_to_string(d.join("error.log"))
        .unwrap()
        .contains("to the error log")
    {
        assert!(Instant::now() < end, "stderr is the error log");
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe {
        libc::close(keep_r);
        libc::close(keep_w);
    }
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_missing_or_unexecutable_converter_is_an_error() {
    let d = tmp("missing");
    let p = CString::new(d.join("nope").display().to_string()).unwrap();
    assert!(spawn_detached(&p, &[p.as_c_str()], -1).is_err());
    fs::write(d.join("plain"), "#!/bin/sh\n").unwrap();
    let p = CString::new(d.join("plain").display().to_string()).unwrap();
    if unsafe { libc::geteuid() } != 0 {
        assert!(spawn_detached(&p, &[p.as_c_str()], -1).is_err(), "not executable");
    }
    let _ = fs::remove_dir_all(&d);
}
