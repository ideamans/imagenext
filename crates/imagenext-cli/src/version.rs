//! `version`: the package, the core and cache layout it uses, the encoders.

use serde_json::json;

use crate::{Out, Program};

pub fn print(out: &Out, program: Program, version: &str) -> i32 {
    let v = imagenext_codec::versions();
    let layout = imagenext_core::settings::LAYOUT_VERSION;
    let core = imagenext_core::CORE_VERSION;
    out.json(&json!({
        "package": program.name(),
        "version": version,
        "core": core,
        "cache_layout": layout,
        "encoders": {"libwebp": v.libwebp, "libavif": v.libavif, "aom": v.aom},
        "target": format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
    }));
    out.line(format!("{} {version}", program.name()));
    out.line(format!("core {core}, cache layout {layout}"));
    out.line(format!("libwebp {}, libavif {}, aom {}", v.libwebp, v.libavif, v.aom));
    0
}
