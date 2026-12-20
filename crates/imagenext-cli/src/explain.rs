//! `explain <url-path> [--accept …]`: what is served for a request, and why.
//!
//! For watch, batch and PHP caches the web server rules decide by existence
//! (AVIF first, then WebP, when accepted); for a module's or the server's
//! cache (an `effective.toml` of another form) the core's decision is shown.

use imagenext_core::{Accepts, Action, Config, Decider, FileStat, Form, Format, MetaRead, MetaStore, Outcome, RelPath};
use serde_json::json;

use crate::fmt::{change, count};
use crate::Out;

pub fn run(out: &Out, config: &Config, url: &str, accept: Option<&str>) -> i32 {
    let path_only = url.split(['?', '#']).next().unwrap_or(url);
    let rel = match RelPath::from_url_path(path_only) {
        Ok(r) => r,
        Err(e) => return out.fail(2, format!("{url}: not a usable request path ({e:?})")),
    };
    let meta = if config.uses_records() {
        MetaStore::open_ro(config).ok().flatten()
    } else {
        None
    };
    let record = meta.as_ref().and_then(|m| m.get(&rel).ok().flatten());
    let accepts = Accepts::parse(accept);
    let decider = Decider::new(config, meta.as_ref(), &imagenext_core::Fs);
    let source = rel.source_path(&config.root);
    let original = FileStat::of(&source);
    let mut formats = Vec::new();
    let mut lines = Vec::new();
    lines.push(format!("request   {url}   Accept: {}", accept.unwrap_or("(none)")));
    match &original {
        Some(o) => lines.push(format!("original  {} ({} bytes)", source.display(), count(o.size))),
        None => lines.push(format!("original  {} does not exist", source.display())),
    }
    let in_scope = decider.is_candidate(&rel);
    for &f in &[Format::Avif, Format::Webp] {
        let wanted = config.wanted_formats().contains(&f);
        let v = rel.variant_path(&config.cache_dir, f);
        let m = rel.mark_path(&config.cache_dir, f);
        let vs = FileStat::of(&v);
        let ms = FileStat::of(&m);
        let current = |s: &Option<FileStat>| match (s, &original) {
            (Some(s), Some(o)) => s.same_time(o),
            _ => false,
        };
        let state = if !wanted {
            "not wanted by the policy".to_string()
        } else if !in_scope {
            "not converted (excluded, hidden, or not an image extension)".to_string()
        } else if let Some(s) = vs.filter(|_| current(&vs)) {
            let before = original.as_ref().map(|o| o.size).unwrap_or(0);
            format!(
                "variant {} bytes ({})   {}",
                count(s.size),
                change(before, s.size),
                v.display()
            )
        } else if vs.is_some() {
            format!("variant out of date (the original changed since)   {}", v.display())
        } else if current(&ms) {
            match record.as_ref().and_then(|r| r.outcome(f).cloned()) {
                Some(Outcome::Rejected { size }) => format!(
                    "not adopted: rejected ({} bytes, min_saving {})",
                    count(size),
                    config.min_saving
                ),
                Some(Outcome::Unsupported { reason }) => format!("not adopted: unsupported ({reason})"),
                Some(Outcome::Failed { reason }) => format!("not adopted: failed ({reason})"),
                _ => "not adopted (rejected, unsupported or failed; see the log)".to_string(),
            }
        } else {
            "not converted yet".to_string()
        };
        lines.push(format!("{:<9} {state}", f.extension()));
        formats.push(json!({"format": f.extension(), "wanted": wanted, "state": state}));
    }
    let rules = matches!(config.form, Form::Batch | Form::Watch | Form::Php);
    let (decision, headers) = if rules {
        if !in_scope {
            (
                "served as is (image/next does not handle it)".to_string(),
                String::new(),
            )
        } else if original.is_none() {
            ("404: the original does not exist".to_string(), String::new())
        } else {
            let pick = crate::gen::rule_formats(config).iter().copied().find(|&f| {
                let ok = match f {
                    Format::Avif => accepts.avif,
                    Format::Webp => accepts.webp,
                };
                ok && FileStat::of(&rel.variant_path(&config.cache_dir, f)).is_some()
            });
            match pick {
                Some(f) => (
                    format!(
                        "the web server rules serve the {} variant {}",
                        f.extension(),
                        rel.variant_path(&config.cache_dir, f).display()
                    ),
                    format!("Content-Type: {}; Vary: Accept", f.content_type()),
                ),
                None => (
                    "the web server rules serve the original".to_string(),
                    format!("Content-Type: {}; Vary: Accept", original_type(&rel)),
                ),
            }
        }
    } else {
        let (action, err) = decider.decide_reporting(&rel, accept);
        if let Some(e) = err {
            out.warn(format!("records: {e}; deciding from the files"));
        }
        match decider.verified(action) {
            Action::Variant { path, format, .. } => (
                format!("the {} variant {}", format.extension(), path.display()),
                format!("Content-Type: {}; Vary: Accept", format.content_type()),
            ),
            Action::Original { convert, vary } => (
                if convert {
                    "the original, and convert it after the response (short_cache)".to_string()
                } else {
                    "the original (long_cache)".to_string()
                },
                format!(
                    "Content-Type: {}{}",
                    original_type(&rel),
                    if vary { "; Vary: Accept" } else { "" }
                ),
            ),
            Action::Pass => (
                "served as is (image/next does not handle it)".to_string(),
                String::new(),
            ),
            Action::NotFound => ("404: the original does not exist".to_string(), String::new()),
            Action::BadPath(e) => (format!("400: malformed path ({e:?})"), String::new()),
        }
    };
    lines.push(format!("decision  {decision}"));
    if !headers.is_empty() {
        lines.push(format!("headers   {headers}"));
    }
    if rules && in_scope && original.is_some() {
        let stale = config.wanted_formats().iter().any(|&f| {
            let v = FileStat::of(&rel.variant_path(&config.cache_dir, f));
            matches!((&v, &original), (Some(v), Some(o)) if !v.same_time(o))
        });
        if stale {
            lines.push(
                "note      an out-of-date variant is still served by the rules until the next run or inventory".into(),
            );
        }
    }
    out.json(&json!({
        "url": url,
        "rel": rel.as_str(),
        "accept": accept,
        "accepts": {"avif": accepts.avif, "webp": accepts.webp},
        "original": original.map(|o| json!({"path": source, "size": o.size})),
        "in_scope": in_scope,
        "formats": formats,
        "decision": decision,
        "headers": headers,
        "record": record.map(|_| true).unwrap_or(false),
    }));
    for l in lines {
        out.line(l);
    }
    0
}

fn original_type(rel: &RelPath) -> &'static str {
    match rel.extension().map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        _ => "image/jpeg",
    }
}
