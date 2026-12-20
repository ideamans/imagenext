//! # imagenext-server
//!
//! The image/next daemon: behind a web server (local mode, `root`) or between
//! a CDN and an origin (proxy mode, `origin`), it answers image requests with
//! the variant or the original and converts after the response with its own
//! worker threads (`jobs`).
//!
//! | Module | |
//! |---|---|
//! | [`app`] | start-up (worker, reset of a stale cache, `effective.toml`), the serve decision |
//! | [`files`] | sending a file: `ETag`, `Last-Modified`, `304`, `Range`, `HEAD` |
//! | [`pool`] | the conversion threads |
//! | [`proxy`] | proxy mode: copies, `revalidate`, `error_cache`, pass-through |
//! | [`net`] | TCP / UNIX socket, routing, graceful stop |
//! | [`run`] | the foreground daemon and its signals |
//! | [`check`], [`service`] | the commands |

pub mod app;
pub mod body;
pub mod check;
pub mod files;
pub mod net;
pub mod pool;
pub mod proxy;
pub mod run;
pub mod service;

/// The LLM reference printed by `imagenext-server llm`.
pub const LLM_REFERENCE: &str = include_str!("llm.md");
