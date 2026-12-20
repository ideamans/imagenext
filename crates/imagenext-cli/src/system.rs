//! Commands that change the system (`service install` / `uninstall`,
//! `reset`): show the plan, ask `Proceed? [y/N]`, check every step, then act
//! only if every check passed. Spec: `docs/en/reference/system-changes.md`.

use std::io::{BufRead, IsTerminal, Write};

use imagenext_core::exit;
use serde_json::json;

use crate::Out;

/// One numbered step of the plan, with indented details.
#[derive(Debug, Clone)]
pub struct Step {
    pub text: String,
    pub details: Vec<String>,
}

impl Step {
    pub fn new(text: impl Into<String>) -> Step {
        Step {
            text: text.into(),
            details: vec![],
        }
    }

    pub fn detail(mut self, d: impl Into<String>) -> Step {
        self.details.push(d.into());
        self
    }
}

/// The result of one check: `ok` or `FAIL` with a hint.
#[derive(Debug, Clone)]
pub struct Check {
    pub ok: bool,
    pub text: String,
    pub hint: Option<String>,
    /// The exit code this failure stands for (default 5; 3 for a held lock).
    pub code: i32,
}

impl Check {
    pub fn ok(text: impl Into<String>) -> Check {
        Check {
            ok: true,
            text: text.into(),
            hint: None,
            code: exit::OK,
        }
    }

    pub fn fail(text: impl Into<String>, hint: Option<String>) -> Check {
        Check {
            ok: false,
            text: text.into(),
            hint,
            code: exit::NOT_CHANGED,
        }
    }

    pub fn from(r: Result<String, (String, Option<String>)>) -> Check {
        match r {
            Ok(t) => Check::ok(t),
            Err((t, h)) => Check::fail(t, h),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub yes: bool,
    pub dry_run: bool,
}

/// A change: the plan, what it will not do, the checks and the action.
/// `act` returns the closing message, or an error after undoing what it did.
pub struct Change<'a> {
    pub steps: Vec<Step>,
    pub will_not: Vec<String>,
    pub checks: Box<dyn Fn() -> Vec<Check> + 'a>,
    pub act: Box<dyn FnOnce() -> Result<String, String> + 'a>,
}

fn print_checks(checks: &[Check]) {
    println!("Checking:");
    for c in checks {
        println!("  {:<5} {}", if c.ok { "ok" } else { "FAIL" }, c.text);
        if let Some(h) = &c.hint {
            for l in h.lines() {
                println!("        {l}");
            }
        }
    }
}

fn checks_json(checks: &[Check]) -> serde_json::Value {
    json!(checks
        .iter()
        .map(|c| json!({"ok": c.ok, "check": c.text, "hint": c.hint}))
        .collect::<Vec<_>>())
}

fn failed_code(checks: &[Check]) -> i32 {
    checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| c.code)
        .find(|&c| c == exit::LOCKED)
        .unwrap_or(exit::NOT_CHANGED)
}

/// Asks `Proceed? [y/N]` on the terminal: `None` when stdin is not one,
/// otherwise whether the answer was yes.
fn ask_terminal(out: &Out) -> Option<bool> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        return None;
    }
    if out.json {
        eprint!("Proceed? [y/N] ");
        let _ = std::io::stderr().flush();
    } else {
        print!("Proceed? [y/N] ");
        let _ = std::io::stdout().flush();
    }
    let mut answer = String::new();
    let _ = stdin.lock().read_line(&mut answer);
    let a = answer.trim().to_ascii_lowercase();
    Some(a == "y" || a == "yes")
}

/// Runs the three steps; returns the exit code (0 done, 1 failed after the
/// checks and undone, 3 locked, 5 nothing was changed).
pub fn run(out: &Out, opts: Options, change: Change<'_>) -> i32 {
    run_with(out, opts, change, &mut |o| ask_terminal(o))
}

/// [`run`] with the question answered by `ask` (`None`: no terminal; tests
/// answer without one).
pub fn run_with(out: &Out, opts: Options, change: Change<'_>, ask: &mut dyn FnMut(&Out) -> Option<bool>) -> i32 {
    let plan_json = json!(change
        .steps
        .iter()
        .map(|s| json!({"step": s.text, "details": s.details}))
        .collect::<Vec<_>>());
    if !out.json {
        println!("This will:");
        for (i, s) in change.steps.iter().enumerate() {
            println!("  {}. {}", i + 1, s.text);
            for d in &s.details {
                println!("       {d}");
            }
        }
        for w in &change.will_not {
            println!("{w}");
        }
    }
    let finish = |result: &str, checks: Option<&[Check]>, message: &str, code: i32| -> i32 {
        out.json(&json!({
            "plan": plan_json,
            "will_not": change.will_not,
            "checks": checks.map(checks_json),
            "result": result,
            "message": message,
            "exit_code": code,
        }));
        if !out.json && !message.is_empty() {
            println!("{message}");
        }
        code
    };
    if opts.dry_run {
        let checks = (change.checks)();
        if !out.json {
            print_checks(&checks);
        }
        return if checks.iter().all(|c| c.ok) {
            finish(
                "dry_run",
                Some(&checks),
                "Dry run: every check passed; nothing was changed.",
                exit::OK,
            )
        } else {
            let code = failed_code(&checks);
            finish("not_changed", Some(&checks), "Dry run: nothing was changed.", code)
        };
    }
    if !opts.yes {
        match ask(out) {
            None => return finish(
                "not_changed",
                None,
                "No terminal to ask: nothing was changed. Run it again with --yes to proceed (or --dry-run to check).",
                exit::NOT_CHANGED,
            ),
            Some(false) => return finish("not_changed", None, "Nothing was changed.", exit::NOT_CHANGED),
            Some(true) => {}
        }
    }
    let checks = (change.checks)();
    if !out.json {
        print_checks(&checks);
    }
    if !checks.iter().all(|c| c.ok) {
        let code = failed_code(&checks);
        return finish("not_changed", Some(&checks), "Nothing was changed.", code);
    }
    match (change.act)() {
        Ok(msg) => finish("done", Some(&checks), &msg, exit::OK),
        Err(e) => {
            eprintln!("error: {e}");
            finish(
                "failed",
                Some(&checks),
                "The steps already made were undone.",
                exit::RUNTIME,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Probe {
        checks_run: Cell<u32>,
        acted: Cell<bool>,
    }

    fn change<'a>(p: &'a Probe, checks: Vec<Check>, act: Result<String, String>) -> Change<'a> {
        Change {
            steps: vec![Step::new("do a thing").detail("in detail")],
            will_not: vec!["It will not do another thing.".into()],
            checks: Box::new(move || {
                p.checks_run.set(p.checks_run.get() + 1);
                checks.clone()
            }),
            act: Box::new(move || {
                p.acted.set(true);
                act
            }),
        }
    }

    fn probe() -> Probe {
        Probe {
            checks_run: Cell::new(0),
            acted: Cell::new(false),
        }
    }

    const QUIET_JSON: Out = Out {
        json: true,
        quiet: true,
    };

    fn never(_: &Out) -> Option<bool> {
        panic!("must not ask")
    }

    #[test]
    fn yes_checks_then_acts() {
        let p = probe();
        let c = change(&p, vec![Check::ok("a"), Check::ok("b")], Ok("done".into()));
        let code = run_with(
            &QUIET_JSON,
            Options {
                yes: true,
                dry_run: false,
            },
            c,
            &mut never,
        );
        assert_eq!(code, exit::OK);
        assert_eq!(p.checks_run.get(), 1);
        assert!(p.acted.get());
    }

    #[test]
    fn a_failed_check_changes_nothing_and_exits_5() {
        let p = probe();
        let c = change(
            &p,
            vec![Check::ok("a"), Check::fail("b", Some("fix b".into()))],
            Ok("".into()),
        );
        let code = run_with(
            &Out::default(),
            Options {
                yes: true,
                dry_run: false,
            },
            c,
            &mut never,
        );
        assert_eq!(code, exit::NOT_CHANGED);
        assert!(!p.acted.get());
    }

    #[test]
    fn a_held_lock_exits_3_even_among_other_failures() {
        let p = probe();
        let mut locked = Check::fail("locked", None);
        locked.code = exit::LOCKED;
        let c = change(&p, vec![Check::fail("other", None), locked], Ok("".into()));
        assert_eq!(
            run_with(
                &QUIET_JSON,
                Options {
                    yes: true,
                    dry_run: false
                },
                c,
                &mut never
            ),
            exit::LOCKED
        );
        assert!(!p.acted.get());
        // The same in a dry run.
        let p = probe();
        let mut locked = Check::fail("locked", None);
        locked.code = exit::LOCKED;
        let c = change(&p, vec![locked], Ok("".into()));
        assert_eq!(
            run_with(
                &QUIET_JSON,
                Options {
                    yes: false,
                    dry_run: true
                },
                c,
                &mut never
            ),
            exit::LOCKED
        );
    }

    #[test]
    fn a_failure_after_the_checks_exits_1() {
        let p = probe();
        let c = change(&p, vec![Check::ok("a")], Err("disk full".into()));
        assert_eq!(
            run_with(
                &QUIET_JSON,
                Options {
                    yes: true,
                    dry_run: false
                },
                c,
                &mut never
            ),
            exit::RUNTIME
        );
        assert!(p.acted.get());
    }

    #[test]
    fn dry_run_checks_only_and_never_asks() {
        for (checks, want) in [
            (vec![Check::ok("a")], exit::OK),
            (vec![Check::fail("a", None)], exit::NOT_CHANGED),
        ] {
            let p = probe();
            let c = change(&p, checks, Ok("".into()));
            // --dry-run wins over --yes too.
            assert_eq!(
                run_with(
                    &Out::default(),
                    Options {
                        yes: true,
                        dry_run: true
                    },
                    c,
                    &mut never
                ),
                want
            );
            assert_eq!(p.checks_run.get(), 1);
            assert!(!p.acted.get());
        }
    }

    #[test]
    fn without_yes_it_asks_and_without_a_terminal_it_stops_before_the_checks() {
        for (answer, want, acted) in [
            (None, exit::NOT_CHANGED, false),
            (Some(false), exit::NOT_CHANGED, false),
            (Some(true), exit::OK, true),
        ] {
            let p = probe();
            let c = change(&p, vec![Check::ok("a")], Ok("ok".into()));
            let mut asked = 0;
            let code = run_with(&QUIET_JSON, Options::default(), c, &mut |_| {
                asked += 1;
                answer
            });
            assert_eq!(asked, 1);
            assert_eq!(code, want, "{answer:?}");
            assert_eq!(p.acted.get(), acted, "{answer:?}");
            assert_eq!(
                p.checks_run.get(),
                u32::from(acted),
                "checks only after a yes: {answer:?}"
            );
        }
    }

    #[test]
    fn check_from_a_result() {
        let c = Check::from(Ok("fine".into()));
        assert!(c.ok && c.code == exit::OK);
        let c = Check::from(Err(("bad".into(), Some("hint".into()))));
        assert!(!c.ok && c.code == exit::NOT_CHANGED && c.hint.as_deref() == Some("hint"));
    }
}
