//! `ngx_http_imagenext_module`: the image/next nginx module.
//!
//! On every image request served as a static file, it decides with `imagenext-core` whether a
//! current variant exists for a client that accepts it, sends that variant itself the way nginx's
//! static module would (`ngx_open_cached_file`, sendfile, `ETag`, `Range`; modelled on
//! `gzip_static`) or lets the static module send the original, adds `Vary` / `Cache-Control`, and
//! after the response starts the bundled converter (`imagenext-convert`) detached. Nothing is
//! converted inside nginx, no thread is started, and a request only `stat`s files and reads small
//! ones (records, slot files).
//!
//! | File | |
//! |---|---|
//! | `module.rs` | the `ngx_module_t`, phase handlers, the header filter, `$imagenext` |
//! | `conf.rs` | the directives and the configuration structures |
//! | `logic.rs` | the decisions that need no nginx (tested by `tests-logic`) |
//! | `runtime.rs` | master start-up (directories, `effective.toml`) and per-worker state |
//! | `serve.rs` | the content handler and the variant |
//! | `spawn.rs` | double fork + exec of the converter |

#![allow(clippy::missing_safety_doc)]

pub mod conf;
pub mod logic;
pub mod module;
pub mod runtime;
pub mod serve;
pub mod spawn;

pub use module::{ngx_http_imagenext_module, ngx_http_imagenext_root_module};
