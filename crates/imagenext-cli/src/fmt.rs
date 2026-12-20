//! Numbers for people: `1,204`, `412.6 MB`, `3m12s`, `-71.3 %`.

use std::time::Duration;

/// `1204` -> `1,204`
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Sizes in 1024s, one decimal: `412.6 MB`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} bytes");
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

/// `3m12s`, `1h04m`, `0.4s`.
pub fn duration(d: Duration) -> String {
    let s = d.as_secs();
    if s < 10 {
        return format!("{:.1}s", d.as_secs_f64());
    }
    if s < 60 {
        return format!("{s}s");
    }
    if s < 3600 {
        return format!("{}m{:02}s", s / 60, s % 60);
    }
    format!("{}h{:02}m", s / 3600, (s % 3600) / 60)
}

/// The change from `before` to `after`: `-71.3 %`.
pub fn change(before: u64, after: u64) -> String {
    if before == 0 {
        return "0.0 %".into();
    }
    let p = (after as f64 - before as f64) / before as f64 * 100.0;
    format!("{p:+.1} %").replace('+', "+")
}

/// `412.6 MB → 118.3 MB (-71.3 %)`
pub fn saving(before: u64, after: u64) -> String {
    format!("{} → {} ({})", bytes(before), bytes(after), change(before, after))
}

/// Local time for people, `2026-12-16 10:12:03`.
pub fn local_time(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    imagenext_core::log::rfc3339(std::time::UNIX_EPOCH + Duration::from_secs(secs.max(0) as u64))
        .replace('T', " ")
        .replace('Z', " UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(count(0), "0");
        assert_eq!(count(1204), "1,204");
        assert_eq!(count(1234567), "1,234,567");
        assert_eq!(bytes(412 * 1024 * 1024 + 600 * 1024), "412.6 MB");
        assert_eq!(bytes(12), "12 bytes");
        assert_eq!(duration(Duration::from_secs(192)), "3m12s");
        assert_eq!(change(1000, 287), "-71.3 %");
    }
}
