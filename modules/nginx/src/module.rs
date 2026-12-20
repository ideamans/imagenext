//! The module definition, the phase handlers, the header filter and `$imagenext`.

use std::ffi::{c_void, CString};
use std::ptr;

use ngx::ffi::*;
use ngx::ngx_string;

use crate::conf;
use crate::logic;
use crate::runtime;
use crate::serve;

static MODULE_CTX: ngx_http_module_t = ngx_http_module_t {
    preconfiguration: Some(preconfiguration),
    postconfiguration: Some(postconfiguration),
    create_main_conf: Some(conf::create_main_conf),
    init_main_conf: Some(conf::init_main_conf),
    create_srv_conf: Some(conf::create_srv_conf),
    merge_srv_conf: None,
    create_loc_conf: Some(conf::create_loc_conf),
    merge_loc_conf: Some(conf::merge_loc_conf),
};

#[used]
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static mut ngx_http_imagenext_module: ngx_module_t = ngx_module_t {
    ctx: ptr::addr_of!(MODULE_CTX) as *mut c_void,
    commands: ptr::addr_of_mut!(conf::COMMANDS) as *mut ngx_command_t,
    type_: NGX_HTTP_MODULE as ngx_uint_t,
    init_module: Some(runtime::init_module),
    init_process: Some(runtime::init_process),
    exit_process: Some(runtime::exit_process),
    ..ngx_module_t::default()
};

/// A helper with only `init_main_conf`, placed before `ngx_http_core_module` (see `config` and
/// [`conf::snapshot_roots`]).
static ROOT_MODULE_CTX: ngx_http_module_t = ngx_http_module_t {
    preconfiguration: None,
    postconfiguration: None,
    create_main_conf: None,
    init_main_conf: Some(conf::snapshot_roots),
    create_srv_conf: None,
    merge_srv_conf: None,
    create_loc_conf: None,
    merge_loc_conf: None,
};

#[used]
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static mut ngx_http_imagenext_root_module: ngx_module_t = ngx_module_t {
    ctx: ptr::addr_of!(ROOT_MODULE_CTX) as *mut c_void,
    commands: ptr::null_mut(),
    type_: NGX_HTTP_MODULE as ngx_uint_t,
    ..ngx_module_t::default()
};

pub fn module() -> &'static ngx_module_t {
    unsafe { &*ptr::addr_of!(ngx_http_imagenext_module) }
}

static mut NEXT_HEADER_FILTER: ngx_http_output_header_filter_pt = None;

// ---------------------------------------------------------------------------
// Request context

/// What was decided for a request (kept in the request's module context; plain data in the
/// request pool).
#[derive(Clone, Copy)]
pub struct Ctx {
    pub server: usize,
    pub decision: Decision,
    pub vary: bool,
    /// 0 none, 1 short cache, 2 long cache.
    pub cache: u8,
    /// Start the converter for `file` after the response.
    pub convert: bool,
    pub reason: &'static str,
    /// The original (nginx's mapped file name, in the request pool).
    pub file: ngx_str_t,
    /// The original relative to the root (in the request pool), for the converter's dedupe.
    pub rel: ngx_str_t,
}

pub use crate::logic::Decision;

pub unsafe fn get_ctx(r: *mut ngx_http_request_t) -> *mut Ctx {
    *(*r).ctx.add(module().ctx_index) as *mut Ctx
}

pub unsafe fn set_ctx(r: *mut ngx_http_request_t, ctx: Ctx) -> bool {
    let p = ngx_palloc((*r).pool, std::mem::size_of::<Ctx>()) as *mut Ctx;
    if p.is_null() {
        return false;
    }
    p.write(ctx);
    *(*r).ctx.add(module().ctx_index) = p as *mut c_void;
    true
}

pub unsafe fn srv_conf<'a>(r: *mut ngx_http_request_t) -> &'a conf::SrvConf {
    &*(*(*r).srv_conf.add(module().ctx_index) as *const conf::SrvConf)
}

pub unsafe fn loc_conf<'a>(r: *mut ngx_http_request_t) -> &'a conf::LocConf {
    &*(*(*r).loc_conf.add(module().ctx_index) as *const conf::LocConf)
}

/// Copies bytes into the request pool.
pub unsafe fn pool_str(pool: *mut ngx_pool_t, s: &[u8]) -> Option<ngx_str_t> {
    let p = ngx_pnalloc(pool, s.len() + 1) as *mut u8;
    if p.is_null() {
        return None;
    }
    ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
    *p.add(s.len()) = 0;
    Some(ngx_str_t { len: s.len(), data: p })
}

// ---------------------------------------------------------------------------
// Configuration hooks

unsafe extern "C" fn preconfiguration(cf: *mut ngx_conf_t) -> ngx_int_t {
    let mut name = ngx_string!("imagenext");
    let v = ngx_http_add_variable(cf, &mut name, NGX_HTTP_VAR_NOCACHEABLE as ngx_uint_t);
    if v.is_null() {
        return NGX_ERROR as ngx_int_t;
    }
    (*v).get_handler = Some(variable);
    (*v).data = 0;
    NGX_OK as ngx_int_t
}

unsafe extern "C" fn postconfiguration(cf: *mut ngx_conf_t) -> ngx_int_t {
    let ctx = (*cf).ctx as *mut ngx_http_conf_ctx_t;
    let cmcf = *(*ctx).main_conf.add(ngx_http_core_module.ctx_index) as *mut ngx_http_core_main_conf_t;
    let push = |phase: usize, h: ngx_http_handler_pt| -> bool {
        let p = ngx_array_push(&mut (*cmcf).phases[phase].handlers) as *mut ngx_http_handler_pt;
        if p.is_null() {
            return false;
        }
        *p = h;
        true
    };
    // Content: registered after the static module (dynamic modules come last), so it runs
    // first, and only where no other handler (proxy_pass, fastcgi_pass…) owns the location.
    if !push(ngx_http_phases_NGX_HTTP_CONTENT_PHASE as usize, Some(serve::content_handler)) {
        return NGX_ERROR as ngx_int_t;
    }
    if !push(ngx_http_phases_NGX_HTTP_LOG_PHASE as usize, Some(log_handler)) {
        return NGX_ERROR as ngx_int_t;
    }
    NEXT_HEADER_FILTER = ngx_http_top_header_filter;
    ngx_http_top_header_filter = Some(header_filter);
    NGX_OK as ngx_int_t
}

// ---------------------------------------------------------------------------
// Header filter: Vary, Cache-Control, X-Imagenext

unsafe fn push_header(r: *mut ngx_http_request_t, key: &'static [u8], value: ngx_str_t) -> bool {
    let h = ngx_list_push(&mut (*r).headers_out.headers) as *mut ngx_table_elt_t;
    if h.is_null() {
        return false;
    }
    (*h).hash = 1;
    #[cfg(nginx1_23_0)]
    {
        (*h).next = ptr::null_mut();
    }
    (*h).key = ngx_str_t {
        len: key.len(),
        data: key.as_ptr() as *mut u8,
    };
    (*h).value = value;
    (*h).lowcase_key = ptr::null_mut();
    true
}

unsafe extern "C" fn header_filter(r: *mut ngx_http_request_t) -> ngx_int_t {
    let ctx = get_ctx(r);
    if !ctx.is_null() && (*r).main == r {
        if logic::status_gets_headers((*r).headers_out.status as usize) {
            let c = *ctx;
            if let Some(rt) = runtime::get(c.server) {
                for (name, value) in logic::response_headers(&rt.config, c.decision, c.reason, c.vary, c.cache) {
                    if let Some(v) = pool_str((*r).pool, value.as_bytes()) {
                        push_header(r, name.as_bytes(), v);
                    }
                }
            }
        }
    }
    match NEXT_HEADER_FILTER {
        Some(next) => next(r),
        None => NGX_ERROR as ngx_int_t,
    }
}

// ---------------------------------------------------------------------------
// After the response: start the converter

unsafe extern "C" fn log_handler(r: *mut ngx_http_request_t) -> ngx_int_t {
    let ctx = get_ctx(r);
    if ctx.is_null() {
        return NGX_OK as ngx_int_t;
    }
    let c = *ctx;
    if c.convert {
        if let Some(rt) = runtime::get_mut(c.server) {
            rt.start_conversion(conf::bytes(&c.file), conf::bytes(&c.rel));
        }
    }
    NGX_OK as ngx_int_t
}

// ---------------------------------------------------------------------------
// $imagenext

unsafe extern "C" fn variable(r: *mut ngx_http_request_t, v: *mut ngx_variable_value_t, _data: usize) -> ngx_int_t {
    let ctx = get_ctx(r);
    let s: &'static str = if ctx.is_null() { "pass" } else { (*ctx).decision.as_str() };
    (*v).set_len(s.len() as u32);
    (*v).set_valid(1);
    (*v).set_no_cacheable(0);
    (*v).set_not_found(0);
    (*v).data = s.as_ptr() as *mut u8;
    NGX_OK as ngx_int_t
}

/// A C string for log messages and paths.
pub fn cstring(b: &[u8]) -> CString {
    CString::new(b.iter().copied().filter(|&c| c != 0).collect::<Vec<u8>>()).unwrap_or_default()
}
