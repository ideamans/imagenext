//! The `inventory` schedule: a cron expression in local time, `@hourly` /
//! `@daily` (and the other `@` names), or an interval counted from the end
//! of the previous inventory.

use std::time::{Duration, Instant, SystemTime};

use imagenext_core::config::Inventory;

pub struct Schedule {
    kind: Kind,
}

enum Kind {
    Interval(Duration),
    Cron(Box<croner::Cron>),
}

impl Schedule {
    pub fn new(inv: &Inventory) -> Result<Schedule, String> {
        Ok(Schedule {
            kind: match inv {
                Inventory::Interval(s) => Kind::Interval(s.as_duration()),
                Inventory::Cron(expr) => {
                    let e = match expr.as_str() {
                        "@midnight" => "@daily",
                        "@annually" => "@yearly",
                        other => other,
                    };
                    Kind::Cron(Box::new(
                        e.parse::<croner::Cron>()
                            .map_err(|err| format!("inventory {expr:?}: {err}"))?,
                    ))
                }
            },
        })
    }

    /// When the next inventory is due, after one that finished `now`.
    pub fn next_after(&self, now: Instant) -> Instant {
        match &self.kind {
            Kind::Interval(d) => now + *d,
            Kind::Cron(c) => {
                let local = chrono::Local::now();
                match c.find_next_occurrence(&local, false) {
                    Ok(t) => {
                        let wait = (t - local).to_std().unwrap_or(Duration::from_secs(60));
                        now + wait.max(Duration::from_secs(1))
                    }
                    Err(_) => now + Duration::from_secs(24 * 3600),
                }
            }
        }
    }

    /// The same as wall-clock time, for logs and `check`.
    pub fn next_wall(&self) -> SystemTime {
        if let Kind::Cron(c) = &self.kind {
            // The occurrence itself: the time computed through Instant loses the
            // fraction of a second and prints 02:59 for 03:00.
            if let Ok(t) = c.find_next_occurrence(&chrono::Local::now(), false) {
                return SystemTime::from(t);
            }
        }
        let now = Instant::now();
        SystemTime::now() + (self.next_after(now) - now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_forms() {
        for s in ["0 3 * * *", "@hourly", "@daily", "@midnight", "4h", "*/15 * * * 1-5"] {
            let inv = Inventory::parse(s).unwrap();
            let sch = Schedule::new(&inv).unwrap();
            let now = Instant::now();
            let next = sch.next_after(now);
            assert!(next > now, "{s}");
            assert!(next - now <= Duration::from_secs(25 * 3600), "{s}");
        }
        let sch = Schedule::new(&Inventory::parse("0 3 * * *").unwrap()).unwrap();
        let t = chrono::DateTime::<chrono::Local>::from(sch.next_wall());
        assert_eq!(t.format("%H:%M:%S").to_string(), "03:00:00");
        let sch = Schedule::new(&Inventory::parse("4h").unwrap()).unwrap();
        let now = Instant::now();
        assert_eq!(sch.next_after(now) - now, Duration::from_secs(4 * 3600));
    }

    #[test]
    fn aliases_errors_and_wall_time() {
        for (alias, same) in [("@midnight", "@daily"), ("@annually", "@yearly")] {
            let a = Schedule::new(&Inventory::Cron(alias.into())).unwrap();
            let b = Schedule::new(&Inventory::Cron(same.into())).unwrap();
            assert_eq!(a.next_wall(), b.next_wall(), "{alias}");
        }
        let e = Schedule::new(&Inventory::Cron("61 * * * *".into())).err().unwrap();
        assert!(e.starts_with("inventory \"61 * * * *\""), "{e}");
        // An interval counts from the end of the last inventory.
        let sch = Schedule::new(&Inventory::parse("90m").unwrap()).unwrap();
        let wall = sch.next_wall().duration_since(SystemTime::now()).unwrap();
        assert!(
            wall > Duration::from_secs(89 * 60) && wall <= Duration::from_secs(90 * 60),
            "{wall:?}"
        );
        // A cron schedule waits at least a second.
        let sch = Schedule::new(&Inventory::Cron("* * * * *".into())).unwrap();
        let now = Instant::now();
        let next = sch.next_after(now);
        assert!(next - now >= Duration::from_secs(1) && next - now <= Duration::from_secs(61));
    }
}
