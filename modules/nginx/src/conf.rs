//! Configuration: the `imagenext { }` block in a `server`, nested `webp { }` / `avif { }` /
//! `log { }`, and `imagenext off;` in a `location`.
//!
//! The block's settings are real nginx directives that exist only inside the block: the block
//! handler switches `cf->cmd_type` to a context bit of our own ([`CTX_BLOCK`], and one per group)
//! and parses the block with `ngx_conf_parse`, as `upstream { }` does with its own context. So
//! nginx itself reports a misplaced setting ("not allowed here"), and `root` inside the block is
//! ours while `root` outside stays nginx's. Each setting goes through
//! [`imagenext_core::Input::set`]; the server's settings are resolved with
//! [`imagenext_core::Config::from_input`] in `init_main_conf`, after the whole `http` block was
//! read and before nginx merges the configurations (so a `root` written only in a location is not
//! mistaken for the server's).

use std::ffi::{c_char, c_void, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;

use imagenext_core::{Config, Form, Platform};
use ngx::core::{Pool, NGX_CONF_ERROR, NGX_CONF_OK};
use ngx::ffi::*;
use ngx::{ngx_conf_log_error, ngx_log_error, ngx_string};

use crate::logic::{self, message, BlockInput};
use crate::module;

/// `cf->cmd_type` inside `imagenext { }` (a bit no nginx context uses).
pub const CTX_BLOCK: u32 = 0x0010_0000;
/// Inside `webp { }`, `avif { }`, `log { }`.
pub const CTX_WEBP: u32 = 0x0020_0000;
pub const CTX_AVIF: u32 = 0x0040_0000;
pub const CTX_LOG: u32 = 0x0080_0000;
const CTX_GROUPS: u32 = CTX_WEBP | CTX_AVIF | CTX_LOG;

/// Per `http` block: the servers that have an `imagenext { }` block.
#[derive(Default)]
pub struct MainConf {
    pub servers: Vec<*mut SrvConf>,
}

/// Per `server`.
#[derive(Default)]
pub struct SrvConf {
    /// While reading: the block as written.
    pub block: Option<Box<Block>>,
    /// After `init_main_conf`: the resolved settings.
    pub server: Option<Box<Server>>,
}

/// An `imagenext { }` block being read.
pub struct Block {
    /// The settings read so far, the open group, the keys set (duplicates are errors).
    pub settings: BlockInput,
    /// Where the block is, for messages after the parse.
    pub file: String,
    pub line: usize,
    /// The server's `ngx_http_core` location configuration (its `root`).
    pub server_clcf: *mut ngx_http_core_loc_conf_t,
    /// The server's own `root`, else the `http` block's, read before nginx merges them (where
    /// a missing root becomes nginx's default `html`): see [`snapshot_roots`].
    pub root: Result<Option<PathBuf>, String>,
}

/// A server with image/next enabled.
pub struct Server {
    /// Index in [`MainConf::servers`], also the index of the worker's runtime.
    pub id: usize,
    pub config: Config,
    /// `extensions`, for the one comparison every request gets.
    pub extensions: Vec<Vec<u8>>,
    /// Set by the master when the state directory cannot be used (`state.mismatch`,
    /// `cache.layout`): every request is passed.
    pub disabled: bool,
    /// Set by the master when the cache was built with other conversion settings
    /// (`config.stale`): workers start the converter, which resets the cache.
    pub stale: bool,
    pub file: String,
    pub line: usize,
}

/// Per `location`: `imagenext off;`.
#[derive(Default)]
pub struct LocConf {
    pub off: Option<bool>,
}

// ---------------------------------------------------------------------------
// Directives

macro_rules! command {
    ($name:literal, $ty:expr, $set:expr, $conf:expr) => {
        ngx_command_t {
            name: ngx_string!($name),
            type_: ($ty) as ngx_uint_t,
            set: Some($set),
            conf: $conf,
            offset: 0,
            post: ptr::null_mut(),
        }
    };
}

macro_rules! setting {
    ($name:literal) => {
        command!($name, CTX_BLOCK | NGX_CONF_1MORE, set_key, NGX_HTTP_SRV_CONF_OFFSET)
    };
}

macro_rules! group_setting {
    ($name:literal) => {
        command!($name, CTX_GROUPS | NGX_CONF_1MORE, set_key, NGX_HTTP_SRV_CONF_OFFSET)
    };
}

macro_rules! group {
    ($name:literal) => {
        command!($name, CTX_BLOCK | NGX_CONF_BLOCK | NGX_CONF_NOARGS, set_group, NGX_HTTP_SRV_CONF_OFFSET)
    };
}

/// Top-level settings: every key of `imagenext_core::config::KEYS` without a dot (keys of
/// other forms too, so the core explains why they do not belong here). `commands_cover_keys`
/// keeps this list in step.
pub const TOP_LEVEL: &[&str] = &[
    "root",
    "cache_dir",
    "state_dir",
    "policy",
    "min_saving",
    "extensions",
    "exclude",
    "icc",
    "max_pixels",
    "max_frames",
    "min_size",
    "max_size",
    "compare_inode",
    "records",
    "records_map_size_mb",
    "records_max_readers",
    "short_cache",
    "long_cache",
    "jobs",
    "min_free",
    "debug_header",
    "group",
    "file_mode",
    "dir_mode",
    "inventory",
    "settle",
    "listen",
    "origin",
    "origin_host",
    "origin_timeout",
    "error_cache",
    "revalidate",
    "admin_token_sha256",
    "background",
];

/// Settings inside the groups (any group: the core rejects `webp.preset`).
pub const IN_GROUPS: &[&str] = &[
    "quality",
    "lossless_png",
    "preset",
    "threads",
    "level",
    "format",
    "file",
    "max_size_mb",
    "keep",
];

pub const NCOMMANDS: usize = 2 + 3 + 34 + 9 + 1;

pub static mut COMMANDS: [ngx_command_t; NCOMMANDS] = [
    command!(
        "imagenext",
        NGX_HTTP_SRV_CONF | NGX_CONF_BLOCK | NGX_CONF_NOARGS,
        set_block,
        NGX_HTTP_SRV_CONF_OFFSET
    ),
    command!("imagenext", NGX_HTTP_LOC_CONF | NGX_CONF_TAKE1, set_location, NGX_HTTP_LOC_CONF_OFFSET),
    group!("webp"),
    group!("avif"),
    group!("log"),
    setting!("root"),
    setting!("cache_dir"),
    setting!("state_dir"),
    setting!("policy"),
    setting!("min_saving"),
    setting!("extensions"),
    setting!("exclude"),
    setting!("icc"),
    setting!("max_pixels"),
    setting!("max_frames"),
    setting!("min_size"),
    setting!("max_size"),
    setting!("compare_inode"),
    setting!("records"),
    setting!("records_map_size_mb"),
    setting!("records_max_readers"),
    setting!("short_cache"),
    setting!("long_cache"),
    setting!("jobs"),
    setting!("min_free"),
    setting!("debug_header"),
    setting!("group"),
    setting!("file_mode"),
    setting!("dir_mode"),
    setting!("inventory"),
    setting!("settle"),
    setting!("listen"),
    setting!("origin"),
    setting!("origin_host"),
    setting!("origin_timeout"),
    setting!("error_cache"),
    setting!("revalidate"),
    setting!("admin_token_sha256"),
    setting!("background"),
    group_setting!("quality"),
    group_setting!("lossless_png"),
    group_setting!("preset"),
    group_setting!("threads"),
    group_setting!("level"),
    group_setting!("format"),
    group_setting!("file"),
    group_setting!("max_size_mb"),
    group_setting!("keep"),
    ngx_command_t::empty(),
];

unsafe fn args<'a>(cf: *mut ngx_conf_t) -> &'a [ngx_str_t] {
    let a = &*(*cf).args;
    std::slice::from_raw_parts(a.elts as *const ngx_str_t, a.nelts)
}

pub unsafe fn bytes<'a>(s: &ngx_str_t) -> &'a [u8] {
    if s.len == 0 || s.data.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts(s.data, s.len)
    }
}

fn conf_error(cf: *mut ngx_conf_t, msg: &str) -> *mut c_char {
    ngx_conf_log_error!(NGX_LOG_EMERG, cf, "{}", msg);
    NGX_CONF_ERROR as *mut c_char
}

unsafe fn http_ctx(cf: *mut ngx_conf_t) -> *mut ngx_http_conf_ctx_t {
    (*cf).ctx as *mut ngx_http_conf_ctx_t
}

/// `imagenext { … }` in a server.
unsafe extern "C" fn set_block(cf: *mut ngx_conf_t, _cmd: *mut ngx_command_t, conf: *mut c_void) -> *mut c_char {
    let srv = &mut *(conf as *mut SrvConf);
    if srv.block.is_some() {
        return conf_error(cf, "\"imagenext\" block is duplicate in this server");
    }
    let ctx = http_ctx(cf);
    let core = ngx_http_core_module.ctx_index;
    let server_clcf = *(*ctx).loc_conf.add(core) as *mut ngx_http_core_loc_conf_t;
    let file = String::from_utf8_lossy(bytes(&(*(*cf).conf_file).file.name)).into_owned();
    let line = (*(*cf).conf_file).line;
    srv.block = Some(Box::new(Block {
        settings: BlockInput::default(),
        file,
        line,
        server_clcf,
        root: Ok(None),
    }));
    let mcf = *(*ctx).main_conf.add(module().ctx_index) as *mut MainConf;
    (*mcf).servers.push(srv as *mut SrvConf);

    let saved = (*cf).cmd_type;
    (*cf).cmd_type = CTX_BLOCK as ngx_uint_t;
    let rv = ngx_conf_parse(cf, ptr::null_mut());
    (*cf).cmd_type = saved;
    rv
}

/// `webp { … }`, `avif { … }`, `log { … }` inside the block.
unsafe extern "C" fn set_group(cf: *mut ngx_conf_t, cmd: *mut ngx_command_t, conf: *mut c_void) -> *mut c_char {
    let srv = &mut *(conf as *mut SrvConf);
    let Some(block) = srv.block.as_mut() else {
        return conf_error(cf, "a group outside an imagenext block");
    };
    let bit = match block.settings.open_group(bytes(&(*cmd).name)) {
        Ok("webp") => CTX_WEBP,
        Ok("avif") => CTX_AVIF,
        Ok(_) => CTX_LOG,
        Err(m) => return conf_error(cf, &m),
    };
    let saved = (*cf).cmd_type;
    (*cf).cmd_type = bit as ngx_uint_t;
    let rv = ngx_conf_parse(cf, ptr::null_mut());
    (*cf).cmd_type = saved;
    if let Some(b) = srv.block.as_mut() {
        b.settings.close_group();
    }
    rv
}

/// A setting inside the block or a group: `policy smallest;`, `exclude a/** b/**;`, `quality 80;`.
unsafe extern "C" fn set_key(cf: *mut ngx_conf_t, cmd: *mut ngx_command_t, conf: *mut c_void) -> *mut c_char {
    let srv = &mut *(conf as *mut SrvConf);
    let Some(block) = srv.block.as_mut() else {
        return conf_error(cf, "a setting outside an imagenext block");
    };
    let values: Vec<&[u8]> = args(cf)[1..].iter().map(|a| bytes(a)).collect();
    match block.settings.set(bytes(&(*cmd).name), &values) {
        Ok(()) => NGX_CONF_OK,
        Err(m) => conf_error(cf, &m),
    }
}

/// `imagenext off;` in a location.
unsafe extern "C" fn set_location(cf: *mut ngx_conf_t, _cmd: *mut ngx_command_t, conf: *mut c_void) -> *mut c_char {
    let loc = &mut *(conf as *mut LocConf);
    if loc.off.is_some() {
        return conf_error(cf, "\"imagenext\" directive is duplicate");
    }
    match logic::location_value(bytes(&args(cf)[1])) {
        Ok(off) => {
            loc.off = Some(off);
            NGX_CONF_OK
        }
        Err(m) => conf_error(cf, &m),
    }
}

// ---------------------------------------------------------------------------
// Configuration structures

fn module() -> &'static ngx_module_t {
    module::module()
}

pub unsafe extern "C" fn create_main_conf(cf: *mut ngx_conf_t) -> *mut c_void {
    Pool::from_ngx_pool((*cf).pool).allocate(MainConf::default()) as *mut c_void
}

pub unsafe extern "C" fn create_srv_conf(cf: *mut ngx_conf_t) -> *mut c_void {
    Pool::from_ngx_pool((*cf).pool).allocate(SrvConf::default()) as *mut c_void
}

pub unsafe extern "C" fn create_loc_conf(cf: *mut ngx_conf_t) -> *mut c_void {
    Pool::from_ngx_pool((*cf).pool).allocate(LocConf::default()) as *mut c_void
}

pub unsafe extern "C" fn merge_loc_conf(_cf: *mut ngx_conf_t, prev: *mut c_void, conf: *mut c_void) -> *mut c_char {
    let prev = &*(prev as *mut LocConf);
    let conf = &mut *(conf as *mut LocConf);
    conf.off = logic::merge_off(prev.off, conf.off);
    NGX_CONF_OK
}

/// A root as nginx stored it (already absolute), unless it contains variables.
unsafe fn root_of(clcf: *mut ngx_http_core_loc_conf_t) -> Result<Option<PathBuf>, String> {
    if clcf.is_null() || (*clcf).root.data.is_null() {
        return Ok(None);
    }
    if !(*clcf).root_lengths.is_null() {
        return Err("the server's root contains variables; set \"root\" inside imagenext { }".into());
    }
    Ok(Some(PathBuf::from(OsStr::from_bytes(bytes(&(*clcf).root)))))
}

/// `init_main_conf` of the helper module `ngx_http_imagenext_root_module`, which `config` orders
/// before `ngx_http_core_module`: nginx initializes and merges module by module, so this runs
/// after the whole `http` block was read but before the core merges the roots (and gives a
/// server without one the default `html`). It records each block's root as written.
pub unsafe extern "C" fn snapshot_roots(cf: *mut ngx_conf_t, _conf: *mut c_void) -> *mut c_char {
    let ctx = http_ctx(cf);
    let mcf = *(*ctx).main_conf.add(module().ctx_index) as *mut MainConf;
    if mcf.is_null() {
        return NGX_CONF_OK;
    }
    let http_clcf = *(*ctx).loc_conf.add(ngx_http_core_module.ctx_index) as *mut ngx_http_core_loc_conf_t;
    for &srv in &(*mcf).servers {
        if let Some(block) = (*srv).block.as_mut() {
            block.root = logic::pick_root(root_of(block.server_clcf), root_of(http_clcf));
        }
    }
    NGX_CONF_OK
}

/// Resolves every server's block once the whole `http` block is read.
pub unsafe extern "C" fn init_main_conf(cf: *mut ngx_conf_t, conf: *mut c_void) -> *mut c_char {
    let mcf = &mut *(conf as *mut MainConf);
    let prefix = PathBuf::from(OsStr::from_bytes(bytes(&(*(*cf).cycle).prefix)));
    let platform = Platform::current();
    let log = (*cf).log;

    for (id, &srv) in mcf.servers.iter().enumerate() {
        let srv = &mut *srv;
        let Some(block) = srv.block.take() else { continue };
        let fail = |msg: String| {
            ngx_log_error!(NGX_LOG_EMERG, log, "imagenext: {} in {}:{}", msg, block.file, block.line);
            NGX_CONF_ERROR as *mut c_char
        };
        let mut input = block.settings.input.clone();
        if input.root.is_none() {
            match &block.root {
                Ok(r) => input.root = r.clone(),
                Err(e) => return fail(e.clone()),
            }
        }
        let config = match Config::from_input(Form::NginxModule, input, &prefix, &platform) {
            Ok(c) => c,
            Err(e) => return fail(message(&e)),
        };
        srv.server = Some(Box::new(Server {
            id,
            extensions: config.extensions.iter().map(|e| e.to_ascii_lowercase().into_bytes()).collect(),
            config,
            disabled: false,
            stale: false,
            file: block.file.clone(),
            line: block.line,
        }));
    }

    // Two servers on one state directory must agree, or each reload would rewrite the
    // other's effective.toml.
    let servers: Vec<&Server> = mcf.servers.iter().filter_map(|&s| (*s).server.as_deref()).collect();
    let configs: Vec<&Config> = servers.iter().map(|s| &s.config).collect();
    if let Some((i, j)) = logic::conflicting_state_dirs(&configs) {
        let (b, a) = (servers[i], servers[j]);
        ngx_log_error!(
            NGX_LOG_EMERG,
            log,
            "imagenext: the servers at {}:{} and {}:{} share the state directory {} but their settings \
             differ; give them the same settings or another state_dir",
            b.file,
            b.line,
            a.file,
            a.line,
            a.config.state_dir.display()
        );
        return NGX_CONF_ERROR as *mut c_char;
    }
    NGX_CONF_OK
}

#[cfg(test)]
mod tests {
    use super::*;
    use imagenext_core::config::KEYS;
    use imagenext_core::Input;

    #[test]
    fn commands_cover_keys() {
        for (key, _, _) in KEYS {
            match key.split_once('.') {
                Some((_, sub)) => assert!(IN_GROUPS.contains(&sub), "{key} has no command"),
                None => assert!(TOP_LEVEL.contains(key), "{key} has no command"),
            }
        }
        assert_eq!(NCOMMANDS, 2 + 3 + TOP_LEVEL.len() + IN_GROUPS.len() + 1);
    }

    #[test]
    fn an_empty_block_resolves_with_the_servers_root() {
        let mut input = Input::default();
        input.root = Some("/var/www/html".into());
        let c = Config::from_input(
            Form::NginxModule,
            input,
            std::path::Path::new("/usr/share/nginx"),
            &Platform::for_os(imagenext_core::platform::Os::Linux),
        )
        .unwrap();
        assert_eq!(c.cache_dir, std::path::Path::new("/var/lib/imagenext/var-www-html/cache"));
        assert_eq!(c.state_dir, std::path::Path::new("/var/lib/imagenext/var-www-html/state"));
    }
}
