//! Sizes (`min_free = "1GB"`) and file modes (`file_mode = "0644"`).
//!
//! Sizes take a unit, `KB`, `MB` or `GB` (case-insensitive), counted in 1024s.
//! `"0"` disables the check. Negative values, fractions, bare numbers other
//! than 0 and unknown units are errors.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A size in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Size(pub u64);

const KIB: u64 = 1024;

/// Parses `"1GB"`, `"512MB"`, `"100KB"` or `"0"`.
pub fn parse_size(text: &str) -> Result<Size, String> {
    let s = text.trim();
    let bad = |why: &str| format!("{text:?} is not a size: {why} (use e.g. 500MB or 1GB; \"0\" disables)");
    if s == "0" {
        return Ok(Size(0));
    }
    let split = s
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(|| bad("a unit is required"))?;
    let (num, unit) = s.split_at(split);
    if num.is_empty() {
        return Err(bad("a number is required"));
    }
    let mult = match unit.to_ascii_uppercase().as_str() {
        "KB" => KIB,
        "MB" => KIB * KIB,
        "GB" => KIB * KIB * KIB,
        _ => return Err(bad(&format!("unknown unit {unit:?}"))),
    };
    let n: u64 = num.parse().map_err(|_| bad("too large"))?;
    n.checked_mul(mult).map(Size).ok_or_else(|| bad("too large"))
}

impl fmt::Display for Size {
    /// The largest unit that divides the size exactly: `1073741824` -> `1GB`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = self.0;
        if b == 0 {
            return f.write_str("0");
        }
        for (unit, m) in [("GB", KIB * KIB * KIB), ("MB", KIB * KIB), ("KB", KIB)] {
            if b.is_multiple_of(m) {
                return write!(f, "{}{unit}", b / m);
            }
        }
        // Not reachable from parsed values; round up to whole KB.
        write!(f, "{}KB", b.div_ceil(KIB))
    }
}

impl std::str::FromStr for Size {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        parse_size(s)
    }
}

impl Serialize for Size {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Size {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Size;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a size such as \"500MB\" or \"1GB\", or \"0\"")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Size, E> {
                if v == 0 {
                    Ok(Size(0))
                } else {
                    Err(E::custom(format!(
                        "{v} is not a size: a unit is required (e.g. \"{v}MB\")"
                    )))
                }
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Size, E> {
                if v < 0 {
                    Err(E::custom(format!("{v} is not a size: negative")))
                } else {
                    self.visit_u64(v as u64)
                }
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Size, E> {
                Err(E::custom(format!("{v} is not a size: use whole numbers with a unit")))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Size, E> {
                parse_size(v).map_err(E::custom)
            }
        }
        d.deserialize_any(V)
    }
}

/// A Unix permission mode, written as an octal string (`"0644"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Mode(pub u32);

pub fn parse_mode(text: &str) -> Result<Mode, String> {
    let s = text.trim();
    let bad = |why: &str| format!("{text:?} is not a mode: {why} (write it as an octal string such as \"0644\")");
    if s.is_empty() || s.len() > 5 || !s.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return Err(bad("octal digits only"));
    }
    let m = u32::from_str_radix(s, 8).map_err(|_| bad("octal digits only"))?;
    if m > 0o777 {
        return Err(bad(
            "only permission bits (at most 0777); setgid is added by image/next",
        ));
    }
    Ok(Mode(m))
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04o}", self.0)
    }
}

impl Serialize for Mode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Mode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Mode;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an octal string such as \"0644\"")
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Mode, E> {
                Err(E::custom(format!(
                    "{v}: write modes as octal strings, e.g. \"0{v}\" (a TOML number is not octal)"
                )))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Mode, E> {
                self.visit_i64(v as i64)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Mode, E> {
                parse_mode(v).map_err(E::custom)
            }
        }
        d.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        for (t, b) in [
            ("0", 0),
            ("1KB", 1024),
            ("1kb", 1024),
            ("500MB", 500 * 1024 * 1024),
            ("1GB", 1024 * 1024 * 1024),
            (" 2gb ", 2 * 1024 * 1024 * 1024),
        ] {
            assert_eq!(parse_size(t), Ok(Size(b)), "{t}");
            assert_eq!(parse_size(&Size(b).to_string()), Ok(Size(b)));
        }
        for bad in ["", "-1GB", "1.5GB", "1TB", "1G", "100", "GB", "1 GB"] {
            assert!(parse_size(bad).is_err(), "accepted {bad:?}");
        }
        assert_eq!(Size(1024 * 1024 * 1024).to_string(), "1GB");
    }

    #[test]
    fn modes() {
        assert_eq!(parse_mode("0644"), Ok(Mode(0o644)));
        assert_eq!(parse_mode("750"), Ok(Mode(0o750)));
        assert_eq!(Mode(0o640).to_string(), "0640");
        for bad in ["", "0844", "rw-r--r--", "02775", "0x1a4"] {
            assert!(parse_mode(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn toml_values_and_messages() {
        #[derive(serde::Deserialize, Debug)]
        #[allow(dead_code)]
        struct T {
            s: Option<Size>,
            m: Option<Mode>,
        }
        let t: T = toml::from_str("s = 0\nm = \"0640\"\n").unwrap();
        assert_eq!((t.s, t.m), (Some(Size(0)), Some(Mode(0o640))));
        for bad in [
            "s = 5",
            "s = -1",
            "s = 1.5",
            "s = \"17179869184GB\"",
            "m = 420",
            "m = -1",
            "m = true",
        ] {
            assert!(toml::from_str::<T>(bad).is_err(), "accepted {bad}");
        }
        assert_eq!("2GB".parse::<Size>(), Ok(Size(2 << 30)));
        assert_eq!(Size(1).to_string(), "1KB", "rounded up");
        assert_eq!(Size(3 << 29).human(), "1.5 GB");
        assert_eq!(Size(5 << 20).human(), "5.0 MB");
        assert_eq!(Size(2048).human(), "2 KB");
    }
}
