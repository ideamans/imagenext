//! Builds the bundled encoders (libwebp, aom, libavif) from the pinned git
//! submodules under `deps/` and compiles the thin C shims in `csrc/`.
//!
//! Only encoders (and their decoders, used to measure quality) are built: no
//! JPEG/PNG/GIF parser written in C is linked. Untrusted input is decoded by
//! the Rust crates instead.

use std::path::{Path, PathBuf};

fn main() {
    // `INX_TYPECHECK_ONLY=1 cargo check --target <other OS>`: type-check the
    // crates that depend on the codec without building the C libraries.
    println!("cargo:rerun-if-env-changed=INX_TYPECHECK_ONLY");
    if std::env::var_os("INX_TYPECHECK_ONLY").is_some() {
        return;
    }
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let deps = root.join("deps");
    for dep in ["libwebp", "aom", "libavif"] {
        if !deps.join(dep).join("CMakeLists.txt").exists() {
            panic!("deps/{dep} is missing. Run `git submodule update --init --recursive` first.");
        }
    }

    let webp = build_libwebp(&deps.join("libwebp"));
    let aom = build_aom(&deps.join("aom"));
    let avif = build_libavif(&deps.join("libavif"), &aom);

    cc::Build::new()
        .file(root.join("csrc/inx_webp.c"))
        .file(root.join("csrc/inx_avif.c"))
        .include(webp.join("include"))
        .include(avif.join("include"))
        .warnings(true)
        .compile("inx_shim");

    for dir in [&webp, &aom, &avif] {
        for lib in ["lib", "lib64"] {
            println!("cargo:rustc-link-search=native={}", dir.join(lib).display());
        }
    }
    // Consumers before providers (order matters for GNU ld).
    // libwebp's CMake names its MSVC libraries libwebp.lib, libwebpmux.lib, ... (aom and avif get no prefix).
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    for lib in ["avif", "aom", "webpmux", "webpdemux", "webp", "sharpyuv"] {
        let prefixed = msvc && lib != "avif" && lib != "aom";
        let name = if prefixed { format!("lib{lib}") } else { lib.to_string() };
        println!("cargo:rustc-link-lib=static={name}");
    }
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os != "windows" {
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=pthread");
    }

    println!("cargo:rerun-if-changed=csrc");
    println!("cargo:rerun-if-changed=build.rs");
}

fn base(src: &Path) -> cmake::Config {
    let mut cfg = cmake::Config::new(src);
    cfg.profile("Release")
        .define("BUILD_SHARED_LIBS", "OFF")
        .define("CMAKE_POSITION_INDEPENDENT_CODE", "ON")
        .define("CMAKE_INSTALL_LIBDIR", "lib");
    if which("ninja") {
        cfg.generator("Ninja");
    }
    cfg
}

fn build_libwebp(src: &Path) -> PathBuf {
    let mut cfg = base(src);
    for opt in [
        "WEBP_BUILD_ANIM_UTILS",
        "WEBP_BUILD_CWEBP",
        "WEBP_BUILD_DWEBP",
        "WEBP_BUILD_GIF2WEBP",
        "WEBP_BUILD_IMG2WEBP",
        "WEBP_BUILD_VWEBP",
        "WEBP_BUILD_WEBPINFO",
        "WEBP_BUILD_WEBPMUX",
        "WEBP_BUILD_EXTRAS",
        "WEBP_BUILD_WEBP_JS",
        "WEBP_BUILD_FUZZTEST",
    ] {
        cfg.define(opt, "OFF");
    }
    cfg.define("WEBP_BUILD_LIBWEBPMUX", "ON").build()
}

fn build_aom(src: &Path) -> PathBuf {
    let mut cfg = base(src);
    for opt in [
        "ENABLE_DOCS",
        "ENABLE_EXAMPLES",
        "ENABLE_TESTDATA",
        "ENABLE_TESTS",
        "ENABLE_TOOLS",
    ] {
        cfg.define(opt, "0");
    }
    cfg.define("CONFIG_PIC", "1");
    // aom uses nasm for x86 SIMD; fall back to plain C when it is missing so
    // the crate still builds (slower) instead of failing outright.
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if (arch == "x86_64" || arch == "x86") && !which("nasm") && !which("yasm") {
        println!("cargo:warning=nasm not found: building aom without SIMD (slow)");
        cfg.define("AOM_TARGET_CPU", "generic");
    }
    cfg.build()
}

fn build_libavif(src: &Path, aom: &Path) -> PathBuf {
    let aom_lib = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        "aom.lib"
    } else {
        "libaom.a"
    };
    let mut cfg = base(src);
    cfg.define("AVIF_CODEC_AOM", "SYSTEM")
        .define("AOM_INCLUDE_DIR", aom.join("include"))
        .define("AOM_LIBRARY", aom.join("lib").join(aom_lib))
        .define("AVIF_BUILD_APPS", "OFF")
        .define("AVIF_BUILD_TESTS", "OFF")
        .define("AVIF_BUILD_EXAMPLES", "OFF")
        .define("AVIF_LIBYUV", "OFF")
        .define("AVIF_LIBSHARPYUV", "OFF")
        .define("AVIF_LIBXML2", "OFF")
        .define("AVIF_JPEG", "OFF")
        .define("AVIF_ZLIBPNG", "OFF");
    cfg.build()
}

fn which(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(cmd).is_file() || dir.join(format!("{cmd}.exe")).is_file())
        })
        .unwrap_or(false)
}
