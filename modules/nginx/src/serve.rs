//! The content handler: decide, then send the variant (as `gzip_static` sends a `.gz`) or let
//! the static module send the original.

use std::ffi::OsStr;
use std::fs::File;
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use imagenext_core::decide::variant_is_current;
use imagenext_core::log::{events, Event};
use imagenext_core::{Action, FileStat, Format, PathError, RelPath};
use ngx::ffi::*;
use ngx::http::Request;

use crate::conf::bytes;
use crate::logic::{self, cache_code, reason_for, RequestView};
use crate::module::{get_ctx, loc_conf, pool_str, set_ctx, srv_conf, Ctx, Decision};
use crate::runtime;

// src/bits.c: the request's bit fields, in C (bindgen's accessors are wrong on nginx >= 1.29).
unsafe extern "C" {
    fn inx_ngx_set_allow_ranges(r: *mut ngx_http_request_t);
    fn inx_ngx_set_root_tested(r: *mut ngx_http_request_t, on: ngx_uint_t);
    fn inx_ngx_header_only(r: *mut ngx_http_request_t) -> ngx_uint_t;
    fn inx_ngx_error_page(r: *mut ngx_http_request_t) -> ngx_uint_t;
}

const DECLINED: ngx_int_t = NGX_DECLINED as ngx_int_t;

unsafe fn accept_header<'a>(r: *mut ngx_http_request_t) -> Option<&'a str> {
    let req = Request::from_ngx_http_request(r);
    for (k, v) in req.headers_in_iterator() {
        if k.as_bytes().eq_ignore_ascii_case(b"accept") {
            return std::str::from_utf8(v.as_bytes()).ok();
        }
    }
    None
}

/// CONTENT phase. Runs only where no other handler owns the location (so `proxy_pass`,
/// `fastcgi_pass` and friends are never touched) and before the static module.
pub unsafe extern "C" fn content_handler(r: *mut ngx_http_request_t) -> ngx_int_t {
    let Some(server) = srv_conf(r).server.as_deref() else {
        return DECLINED;
    };
    // The comparisons every other request gets. A context means decided already (an internal
    // redirect keeps no context, so not that).
    let view = RequestView {
        main: (*r).main == r,
        get_or_head: (*r).method & (NGX_HTTP_GET | NGX_HTTP_HEAD) as ngx_uint_t != 0,
        extension: bytes(&(*r).exten),
        location_off: loc_conf(r).off == Some(true),
        decided: !get_ctx(r).is_null(),
        uri: bytes(&(*r).uri),
    };
    if !logic::eligible(&view, &server.extensions) {
        return DECLINED;
    }
    let Some(rt) = runtime::get_mut(server.id) else {
        return DECLINED; // disabled by the master (state.mismatch, cache.layout)
    };

    let mut path = ngx_str_t {
        len: 0,
        data: ptr::null_mut(),
    };
    let mut root: usize = 0;
    if ngx_http_map_uri_to_path(r, &mut path, &mut root, 0).is_null() {
        return NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t;
    }
    path.len -= 1; // without the NUL
    let file_bytes = bytes(&path);
    let file = Path::new(OsStr::from_bytes(file_bytes));
    let rel = match RelPath::from_file(&rt.config.root, file) {
        Ok(rel) => rel,
        Err(PathError::OutsideRoot) => return DECLINED, // an alias or another root
        Err(e) => {
            rt.log.emit(Event::debug(events::PATH_REJECTED).field("path", file.display().to_string()).err(format!("{e:?}")));
            return NGX_HTTP_BAD_REQUEST as ngx_int_t;
        }
    };
    let accept = accept_header(r);
    let stale = rt.stale();
    let (action, store_error) = rt.decider().decide_reporting(&rel, accept);
    if let Some(e) = store_error {
        rt.log.error(events::STORE_ERROR, &e);
    }

    let Some(rel_s) = pool_str((*r).pool, rel.as_str().as_bytes()) else {
        return NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t;
    };
    let base = Ctx {
        server: server.id,
        decision: Decision::Original,
        vary: false,
        cache: 0,
        convert: false,
        reason: "",
        file: path,
        rel: rel_s,
    };

    match action {
        Action::Pass | Action::NotFound => DECLINED,
        Action::BadPath(e) => {
            rt.log.emit(Event::debug(events::PATH_REJECTED).path(rel.as_str()).err(format!("{e:?}")));
            NGX_HTTP_BAD_REQUEST as ngx_int_t
        }
        Action::Original { convert, vary } => {
            let a = Action::Original { convert, vary };
            let convert = convert || stale;
            original(r, rt, base, convert, vary, cache_code(a.cache_class()), reason_for(convert, vary))
        }
        Action::Variant {
            path: vpath,
            format,
            original: orig,
            convert,
        } => {
            // `convert`: another wanted format is not known yet (`policy smallest`).
            match send_variant(r, rt, &base, &vpath, format, &orig, stale || convert) {
                Sent::Done(rc) => rc,
                // Not there, not current, or unreadable: the original, converted again.
                Sent::Stale => {
                    let a = Action::stale_variant();
                    original(r, rt, base, true, true, cache_code(a.cache_class()), "changed")
                }
            }
        }
    }
}

/// The static module sends the original; we only remember what to add and what to start.
unsafe fn original(
    r: *mut ngx_http_request_t,
    rt: &mut runtime::Runtime,
    mut ctx: Ctx,
    convert: bool,
    vary: bool,
    cache: u8,
    reason: &'static str,
) -> ngx_int_t {
    let (decision, start, reason) = logic::original_outcome(convert, convert && rt.disk_ok(), reason);
    ctx.decision = decision;
    ctx.vary = vary;
    ctx.cache = cache;
    ctx.convert = start;
    ctx.reason = reason;
    if !set_ctx(r, ctx) {
        return NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t;
    }
    DECLINED
}

enum Sent {
    Done(ngx_int_t),
    Stale,
}

/// Opens the variant through nginx's open file cache, checks it with `fstat` against the
/// original (a record may be wrong; the cache may hold an old descriptor), and sends it.
unsafe fn send_variant(
    r: *mut ngx_http_request_t,
    rt: &mut runtime::Runtime,
    base: &Ctx,
    vpath: &Path,
    format: Format,
    original: &FileStat,
    convert: bool,
) -> Sent {
    let clcf = *(*r).loc_conf.add(ngx_http_core_module.ctx_index) as *mut ngx_http_core_loc_conf_t;
    let Some(mut path) = pool_str((*r).pool, vpath.as_os_str().as_bytes()) else {
        return Sent::Done(NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t);
    };
    let mut of: ngx_open_file_info_t = std::mem::zeroed();
    of.read_ahead = (*clcf).read_ahead;
    of.directio = (*clcf).directio;
    of.valid = (*clcf).open_file_cache_valid;
    of.min_uses = (*clcf).open_file_cache_min_uses;
    of.set_errors((*clcf).open_file_cache_errors as u32);
    of.set_events((*clcf).open_file_cache_events as u32);
    if ngx_http_set_disable_symlinks(r, clcf, &mut path, &mut of) != NGX_OK as ngx_int_t {
        return Sent::Done(NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t);
    }
    if ngx_open_cached_file((*clcf).open_file_cache, &mut path, &mut of, (*r).pool) != NGX_OK as ngx_int_t {
        if of.err != 0 && of.err != libc::ENOENT && of.err != libc::ENOTDIR {
            rt.log.emit(
                Event::error(events::FS_ERROR)
                    .path(vpath.display().to_string())
                    .err(std::io::Error::from_raw_os_error(of.err)),
            );
        }
        return Sent::Stale;
    }
    if of.is_dir() != 0 || of.is_file() == 0 {
        return Sent::Stale;
    }
    let f = ManuallyDrop::new(File::from_raw_fd(of.fd));
    match f.metadata() {
        Ok(md) if variant_is_current(&FileStat::from_metadata(&md), original) => {}
        _ => return Sent::Stale,
    }

    let mut ctx = *base;
    // Built with other settings, or another format still to make: still sent with the short
    // cache, and the converter runs afterwards (resetting a stale cache first).
    let (decision, cache, start) = logic::variant_outcome(format, convert, convert && rt.disk_ok());
    ctx.decision = decision;
    ctx.vary = true;
    ctx.cache = cache;
    ctx.convert = start;
    if !set_ctx(r, ctx) {
        return Sent::Done(NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t);
    }

    inx_ngx_set_root_tested(r, if inx_ngx_error_page(r) != 0 { 0 } else { 1 });
    let rc = ngx_http_discard_request_body(r);
    if rc != NGX_OK as ngx_int_t {
        return Sent::Done(rc);
    }
    (*r).headers_out.status = NGX_HTTP_OK as ngx_uint_t;
    (*r).headers_out.content_length_n = of.size;
    (*r).headers_out.last_modified_time = of.mtime;
    if ngx_http_set_etag(r) != NGX_OK as ngx_int_t {
        return Sent::Done(NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t);
    }
    let ct: &'static str = format.content_type();
    (*r).headers_out.content_type = ngx_str_t {
        len: ct.len(),
        data: ct.as_ptr() as *mut u8,
    };
    (*r).headers_out.content_type_len = ct.len();
    (*r).headers_out.content_type_lowcase = ptr::null_mut();
    inx_ngx_set_allow_ranges(r);

    let b = ngx_pcalloc((*r).pool, std::mem::size_of::<ngx_buf_t>()) as *mut ngx_buf_t;
    if b.is_null() {
        return Sent::Done(NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t);
    }
    (*b).file = ngx_pcalloc((*r).pool, std::mem::size_of::<ngx_file_t>()) as *mut ngx_file_t;
    if (*b).file.is_null() {
        return Sent::Done(NGX_HTTP_INTERNAL_SERVER_ERROR as ngx_int_t);
    }
    let rc = ngx_http_send_header(r);
    if rc == NGX_ERROR as ngx_int_t || rc > NGX_OK as ngx_int_t || inx_ngx_header_only(r) != 0 {
        return Sent::Done(rc);
    }
    (*b).file_pos = 0;
    (*b).file_last = of.size;
    (*b).set_in_file(if of.size > 0 { 1 } else { 0 });
    (*b).set_last_buf(1);
    (*b).set_last_in_chain(1);
    (*b).set_sync(if of.size > 0 { 0 } else { 1 });
    (*(*b).file).fd = of.fd;
    (*(*b).file).name = path;
    (*(*b).file).log = (*(*r).connection).log;
    (*(*b).file).set_directio(of.is_directio());
    let mut out = ngx_chain_t {
        buf: b,
        next: ptr::null_mut(),
    };
    Sent::Done(ngx_http_output_filter(r, &mut out))
}
