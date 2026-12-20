//! Lengths of time in settings and options: `"5s"`, `"5m"`, `"2h"`, `"1d"`,
//! combinations such as `"1h30m"`, or a bare number of seconds (`300` or
//! `"300"`). Negative values, fractions and unknown units are errors.

use std::fmt;
use std::time::Duration;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A parsed duration, whole seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seconds(pub u64);

/// The longest duration accepted: 100 years. Callers add durations to
/// `Instant` / `SystemTime`, which panics on overflow (`inventory =
/// "18446744073709551615"` would panic in the watch's scheduler).
pub const MAX: Seconds = Seconds(36_500 * 86_400);

fn bounded(n: u64) -> Option<Seconds> {
    (n <= MAX.0).then_some(Seconds(n))
}

impl Seconds {
    pub fn as_duration(self) -> Duration {
        Duration::from_secs(self.0)
    }
}

/// Why a duration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

fn unit_seconds(u: char) -> Option<u64> {
    match u {
        's' => Some(1),
        'm' => Some(60),
        'h' => Some(3600),
        'd' => Some(86_400),
        _ => None,
    }
}

/// Parses `"1h30m"`, `"5s"`, `"300"`.
pub fn parse(text: &str) -> Result<Seconds, ParseError> {
    let s = text.trim();
    let bad = |why: &str| {
        ParseError(format!(
            "{text:?} is not a duration: {why} (use e.g. 30s, 5m, 2h, 1d or 1h30m)"
        ))
    };
    if s.is_empty() {
        return Err(bad("empty"));
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return s
            .parse()
            .ok()
            .and_then(bounded)
            .ok_or_else(|| bad("too large (100 years at most)"));
    }
    let mut total: u64 = 0;
    let mut number = String::new();
    let mut last_unit: Option<u64> = None;
    for c in s.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let Some(unit) = unit_seconds(c) else {
            return Err(bad(&format!("unknown unit {c:?}")));
        };
        if number.is_empty() {
            return Err(bad("a unit without a number"));
        }
        if last_unit.is_some_and(|l| unit >= l) {
            return Err(bad("units must go from larger to smaller, each once"));
        }
        let n: u64 = number.parse().map_err(|_| bad("too large"))?;
        total = n
            .checked_mul(unit)
            .and_then(|v| total.checked_add(v))
            .ok_or_else(|| bad("too large"))?;
        number.clear();
        last_unit = Some(unit);
    }
    if !number.is_empty() {
        return Err(bad("a number without a unit after another unit"));
    }
    bounded(total).ok_or_else(|| bad("too large (100 years at most)"))
}

impl fmt::Display for Seconds {
    /// The shortest form with units: `90` -> `"1m30s"`, `0` -> `"0s"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut rest = self.0;
        if rest == 0 {
            return f.write_str("0s");
        }
        for (unit, size) in [('d', 86_400), ('h', 3600), ('m', 60), ('s', 1)] {
            if rest >= size {
                write!(f, "{}{unit}", rest / size)?;
                rest %= size;
            }
        }
        Ok(())
    }
}

impl std::str::FromStr for Seconds {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse(s)
    }
}

impl Serialize for Seconds {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Seconds {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Seconds;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a duration such as \"5s\", \"2h\", \"1h30m\" or a number of seconds")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Seconds, E> {
                bounded(v).ok_or_else(|| E::custom(format!("{v} is not a duration: too large (100 years at most)")))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Seconds, E> {
                let v = u64::try_from(v).map_err(|_| E::custom(format!("{v} is not a duration: negative")))?;
                self.visit_u64(v)
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Seconds, E> {
                Err(E::custom(format!("{v} is not a duration: use whole seconds")))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Seconds, E> {
                parse(v).map_err(E::custom)
            }
        }
        d.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_and_bare_seconds() {
        for (text, secs) in [
            ("5s", 5),
            ("5m", 300),
            ("2h", 7200),
            ("1d", 86_400),
            ("1h30m", 5400),
            ("1d2h3m4s", 93_784),
            ("300", 300),
            ("0", 0),
            ("0s", 0),
            (" 10m ", 600),
        ] {
            assert_eq!(parse(text), Ok(Seconds(secs)), "{text}");
        }
    }

    #[test]
    fn refuses_what_is_not_a_duration() {
        for text in [
            "",
            "-5",
            "-5s",
            "1.5h",
            "5x",
            "h",
            "5ms",
            "1m1h",
            "1h1h",
            "1h30",
            "5 s",
            "99999999999999999999",
        ] {
            assert!(parse(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn display_round_trips() {
        for secs in [0, 1, 59, 60, 61, 3599, 3600, 5400, 86_400, 93_784, 10_000_000] {
            let s = Seconds(secs);
            assert_eq!(parse(&s.to_string()), Ok(s), "{s}");
        }
        assert_eq!(Seconds(5400).to_string(), "1h30m");
    }

    #[test]
    fn toml_numbers_and_strings() {
        #[derive(Deserialize)]
        struct T {
            a: Seconds,
            b: Seconds,
            c: Seconds,
        }
        let t: T = toml::from_str("a = \"1d\"\nb = 300\nc = \"300\"\n").unwrap();
        assert_eq!((t.a, t.b, t.c), (Seconds(86_400), Seconds(300), Seconds(300)));
        for bad in ["a = -1", "a = 1.5", "a = \"1y\"", "a = true"] {
            #[derive(Deserialize, Debug)]
            #[allow(dead_code)]
            struct One {
                a: Seconds,
            }
            assert!(toml::from_str::<One>(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn at_most_a_hundred_years() {
        // Durations are added to Instant / SystemTime: an unbounded one panics there.
        assert_eq!(parse("36500d"), Ok(MAX));
        assert_eq!(parse(&MAX.0.to_string()), Ok(MAX));
        for text in [
            "36501d",
            "36500d1s",
            "18446744073709551615",
            "99999999999d",
            "5124095576030431h",
        ] {
            let e = parse(text).unwrap_err();
            assert!(e.to_string().contains("too large"), "{text}: {e}");
        }
        #[derive(Deserialize, Debug)]
        #[allow(dead_code)]
        struct One {
            a: Seconds,
        }
        assert!(toml::from_str::<One>("a = 9223372036854775807").is_err());
        assert!(toml::from_str::<One>("a = 3153600000").is_ok());
        let _ = std::time::Instant::now() + MAX.as_duration();
        let _ = std::time::SystemTime::now() + MAX.as_duration();
        assert_eq!("2h".parse::<Seconds>(), Ok(Seconds(7200)));
        assert_eq!(Seconds(90).as_duration(), Duration::from_secs(90));
    }
}
