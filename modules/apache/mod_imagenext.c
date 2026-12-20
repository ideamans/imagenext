/*
 * mod_imagenext - image/next for Apache httpd 2.4.
 *
 * Thin by design: the settings, the decision and the master's preparation live in
 * imagenext-core (linked through imagenext-ffi, include/imagenext.h). This file only
 * speaks Apache:
 *
 *   - directives: `ImageNext On|Off` plus one `ImageNext<Setting>` per setting,
 *     built from the core's key list when the module is loaded (paths and
 *     permissions only in the server configuration and virtual hosts);
 *   - check_config: every virtual host that says `ImageNext On` is validated by the
 *     core, so `apachectl configtest` reports bad values;
 *   - post_config (master, root): create the site's directories, hand them to the
 *     Apache user, write <state_dir>/effective.toml;
 *   - fixups (last): for GET/HEAD of a static file whose extension is in
 *     `extensions`, decide. A variant is opened and checked with fstat, then
 *     r->filename / r->finfo / Content-Type are swapped and our handler sends the
 *     opened file the way the default handler does (sendfile, ETag, Last-Modified,
 *     Range and 304 through the standard filters). An original is left to Apache
 *     with Vary / Cache-Control added;
 *   - after the response (cleanup of the request pool, which Apache destroys once
 *     the response has been written): start the bundled converter with
 *     fork + fork + setsid + execve, never waiting for it.
 *
 * No threads, no conversion, no locks in the web server process. Every decision (which
 * requests are ours, extensions, On|Off merging, where settings may appear, the
 * response headers) is made by imagenext-ffi from plain values and tested there; this
 * file copies request_rec / cmd_parms fields in and the results out.
 */

#include "httpd.h"
#include "http_config.h"
#include "http_core.h"
#include "http_log.h"
#include "http_main.h"
#include "http_protocol.h"
#include "http_request.h"
#include "ap_mpm.h"
#include "unixd.h"
#include "util_filter.h"

#include "apr_strings.h"
#include "apr_buckets.h"
#include "apr_portable.h"

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <string.h>
#include <strings.h>
#include <grp.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>
#if defined(__linux__)
#include <sys/syscall.h>
#endif

#include "imagenext.h"
#include "inx_spawn.h"

/* The Makefile writes the converter's path here (CONVERTER=...). */
#if defined(__has_include)
#if __has_include("inx_config.h")
#include "inx_config.h"
#endif
#endif
#ifndef INX_CONVERTER
#define INX_CONVERTER "/usr/libexec/imagenext/apache/imagenext-convert"
#endif
#define INX_HANDLER "imagenext-variant"
#define INX_MAX_DIRECTIVES 96

module AP_MODULE_DECLARE_DATA imagenext_module;
APLOG_USE_MODULE(imagenext);

typedef struct {
    const char *key;
    const char *value;
} inx_pair;

/* Per directory (and the virtual host's defaults). */
typedef struct {
    int enabled;               /* -1 unset, 0 Off, 1 On */
    apr_array_header_t *pairs; /* inx_pair, non-path settings in merge order */
    int local;                 /* settings come from a directory / .htaccess */
} inx_dir_conf;

/* Per server / virtual host. */
typedef struct {
    apr_array_header_t *paths; /* inx_pair, server-only settings */
    int used;                  /* `ImageNext On` appears for this server: prepare a site */
    inx_site *site;
    int warned;
} inx_srv_conf;

typedef struct {
    apr_file_t *variant;
} inx_req;

typedef struct {
    const inx_site *site;
    const char *effective;
    const char *file;
} inx_spawn;

/* ---- configuration ------------------------------------------------------ */

static void *create_dir_conf(apr_pool_t *p, char *dir)
{
    inx_dir_conf *c = apr_pcalloc(p, sizeof(*c));
    (void)dir;
    c->enabled = -1;
    c->pairs = apr_array_make(p, 4, sizeof(inx_pair));
    return c;
}

static void *merge_dir_conf(apr_pool_t *p, void *basev, void *addv)
{
    inx_dir_conf *base = basev, *add = addv;
    inx_dir_conf *c = apr_pcalloc(p, sizeof(*c));
    c->enabled = inx_merge_enabled(base->enabled, add->enabled);
    c->pairs = apr_array_append(p, base->pairs, add->pairs);
    c->local = base->local || add->local;
    return c;
}

static void *create_srv_conf(apr_pool_t *p, server_rec *s)
{
    inx_srv_conf *c = apr_pcalloc(p, sizeof(*c));
    (void)s;
    c->paths = apr_array_make(p, 2, sizeof(inx_pair));
    c->used = -1;
    return c;
}

static void *merge_srv_conf(apr_pool_t *p, void *basev, void *addv)
{
    inx_srv_conf *base = basev, *add = addv;
    inx_srv_conf *c = apr_pcalloc(p, sizeof(*c));
    c->paths = apr_array_append(p, base->paths, add->paths);
    c->used = add->used != -1 ? add->used : base->used;
    return c;
}

static int in_htaccess(cmd_parms *cmd)
{
    /* ap_parse_htaccess() parses with the request pool as both pools. */
    return cmd->pool == cmd->temp_pool;
}

static const char *set_enabled(cmd_parms *cmd, void *dirv, int on)
{
    inx_dir_conf *d = dirv;
    d->enabled = on ? 1 : 0;
    if (on && !in_htaccess(cmd)) {
        inx_srv_conf *sc = ap_get_module_config(cmd->server->module_config, &imagenext_module);
        sc->used = 1;
    }
    return NULL;
}

static const char *set_setting(cmd_parms *cmd, void *dirv, const char *arg)
{
    const char *key = cmd->info;
    const inx_directive *dir = inx_directive_find(key);
    const char *value = arg;
    char *err;

    if (!dir)
        return apr_psprintf(cmd->pool, "%s: unknown setting", cmd->cmd->name);

    if (dir->list) {
        /* RAW_ARGS: split like Apache does (quotes allowed), join with spaces. */
        const char *rest = arg, *w;
        char *joined = "";
        while (*rest && *(w = ap_getword_conf(cmd->temp_pool, &rest))) {
            joined = *joined ? apr_pstrcat(cmd->temp_pool, joined, " ", w, NULL)
                             : apr_pstrdup(cmd->temp_pool, w);
        }
        value = joined;
    }
    if ((err = inx_check_value(key, value)) != NULL) {
        const char *m = apr_psprintf(cmd->pool, "%s: %s", cmd->cmd->name, err);
        inx_string_free(err);
        return m;
    }

    if (dir->server_only) {
        /* RSRC_CONF only: Apache has refused it in directories and .htaccess. */
        inx_srv_conf *sc = ap_get_module_config(cmd->server->module_config, &imagenext_module);
        inx_pair *p = apr_array_push(sc->paths);
        p->key = key;
        p->value = apr_pstrdup(cmd->pool, value);
        return NULL;
    }

    if (cmd->path) {
        /* A <Directory> or an .htaccess: only at the document root. */
        core_server_config *core = ap_get_core_module_config(cmd->server->module_config);
        const char *docroot = core ? core->ap_document_root : NULL;
        if (!inx_settings_allowed_in(docroot, cmd->path)) {
            return apr_psprintf(cmd->pool,
                                "%s is accepted only in the server configuration, a virtual host or the .htaccess "
                                "at the document root (%s); in %s, only `ImageNext On|Off` is accepted",
                                cmd->cmd->name, docroot, cmd->path);
        }
        ((inx_dir_conf *)dirv)->local = 1;
    }
    {
        inx_pair *p = apr_array_push(((inx_dir_conf *)dirv)->pairs);
        p->key = key;
        p->value = apr_pstrdup(cmd->pool, value);
    }
    return NULL;
}

/* Filled from the core's key list when the module is loaded (before Apache reads
 * the table): one place defines every setting. */
static command_rec inx_cmds[INX_MAX_DIRECTIVES + 2];

#ifdef AP_HAVE_DESIGNATED_INITIALIZER
#define INX_FUNC_TAKE1(f) { .take1 = (f) }
#define INX_FUNC_FLAG(f) { .flag = (f) }
#define INX_FUNC_RAW(f) { .raw_args = (f) }
#else
#define INX_FUNC_TAKE1(f) (cmd_func)(f)
#define INX_FUNC_FLAG(f) (cmd_func)(f)
#define INX_FUNC_RAW(f) (cmd_func)(f)
#endif

static const char *set_setting_raw(cmd_parms *cmd, void *dirv, const char *args)
{
    return set_setting(cmd, dirv, args);
}

__attribute__((constructor)) static void inx_build_cmds(void)
{
    size_t i, n = inx_directive_count(), k = 0;
    command_rec on = {"ImageNext", INX_FUNC_FLAG(set_enabled), NULL, RSRC_CONF | OR_FILEINFO, FLAG,
                      "ImageNext On|Off: serve WebP / AVIF variants here (default Off)"};
    inx_cmds[k++] = on;
    for (i = 0; i < n && k < INX_MAX_DIRECTIVES; i++) {
        const inx_directive *d = inx_directive_at(i);
        command_rec c;
        if (!d)
            continue;
        memset(&c, 0, sizeof(c));
        c.name = d->name;
        c.cmd_data = (void *)d->key;
        c.req_override = d->server_only ? RSRC_CONF : (RSRC_CONF | OR_FILEINFO);
        c.errmsg = d->help;
        if (d->list) {
            cmd_func f = INX_FUNC_RAW(set_setting_raw);
            c.func = f;
            c.args_how = RAW_ARGS;
        } else {
            cmd_func f = INX_FUNC_TAKE1(set_setting);
            c.func = f;
            c.args_how = TAKE1;
        }
        inx_cmds[k++] = c;
    }
    memset(&inx_cmds[k], 0, sizeof(command_rec)); /* terminator */
}

/* ---- logging ------------------------------------------------------------ */

static void log_line(void *ctx, int level, const char *line)
{
    server_rec *s = ctx;
    int l = inx_log_level(level, APLOG_ERR, APLOG_WARNING, APLOG_INFO, APLOG_DEBUG);
    ap_log_error(APLOG_MARK, l, 0, s, "%s", line);
}

/* ---- start-up ------------------------------------------------------------- */

static apr_status_t free_site(void *site)
{
    inx_site_free(site);
    return APR_SUCCESS;
}

static const char **pair_args(apr_pool_t *p, const apr_array_header_t *a)
{
    const char **kv = apr_palloc(p, sizeof(char *) * (2 * a->nelts + 1));
    int i;
    for (i = 0; i < a->nelts; i++) {
        const inx_pair *x = &APR_ARRAY_IDX(a, i, inx_pair);
        kv[2 * i] = x->key;
        kv[2 * i + 1] = x->value;
    }
    return kv;
}

static const char *server_label(apr_pool_t *p, server_rec *s)
{
    if (!s->is_virtual)
        return "the main server";
    return apr_psprintf(p, "virtual host %s (%s:%d)", s->server_hostname ? s->server_hostname : "?",
                        s->defn_name ? s->defn_name : "?", s->defn_line_number);
}

static int inx_check_config(apr_pool_t *pconf, apr_pool_t *plog, apr_pool_t *ptemp, server_rec *s)
{
    server_rec *sv;
    int rv = OK;
    (void)plog;
    for (sv = s; sv; sv = sv->next) {
        inx_srv_conf *sc = ap_get_module_config(sv->module_config, &imagenext_module);
        inx_dir_conf *dc = ap_get_module_config(sv->lookup_defaults, &imagenext_module);
        core_server_config *core = ap_get_core_module_config(sv->module_config);
        char *err = NULL;
        inx_site *site;
        sc->site = NULL;
        if (sc->used != 1)
            continue;
        site = inx_site_new(pair_args(ptemp, sc->paths), sc->paths->nelts, pair_args(ptemp, dc->pairs),
                            dc->pairs->nelts, core ? core->ap_document_root : NULL, ap_server_root, log_line, sv,
                            &err);
        if (!site) {
            ap_log_error(APLOG_MARK, APLOG_STARTUP | APLOG_ERR, 0, NULL, "mod_imagenext: %s: %s",
                         server_label(ptemp, sv), err ? err : "invalid settings");
            if (err)
                inx_string_free(err);
            rv = !OK;
            continue;
        }
        apr_pool_cleanup_register(pconf, site, free_site, apr_pool_cleanup_null);
        sc->site = site;
    }
    return rv;
}

/* The conversion settings changed (config.stale): let the converter reset the cache
 * now, as the Apache user, and wait for it (it only deletes files). Run by the
 * master at start-up and on every reload. */
static void reset_stale(server_rec *s, const inx_site *site)
{
    pid_t pid;
    int status = 0;
    if (access(INX_CONVERTER, X_OK) != 0) {
        inx_site_log_spawn_failed(site, INX_CONVERTER);
        return;
    }
    pid = fork();
    if (pid == 0) {
        char *const argv[] = {(char *)INX_CONVERTER, (char *)"--config", (char *)inx_site_effective_path(site),
                              (char *)"--reset-if-stale", NULL};
        char *const envp[] = {(char *)"PATH=/usr/sbin:/usr/bin:/sbin:/bin", (char *)"LC_ALL=C", NULL};
        if (geteuid() == 0) {
            if (setgid(ap_unixd_config.group_id) != 0 || setgroups(0, NULL) != 0 ||
                setuid(ap_unixd_config.user_id) != 0)
                _exit(126);
        }
        execve(INX_CONVERTER, argv, envp);
        _exit(127);
    }
    if (pid < 0) {
        inx_site_log_spawn_failed(site, "fork");
        return;
    }
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR)
        ;
    ap_log_error(APLOG_MARK, APLOG_NOTICE, 0, s,
                 "mod_imagenext: site %s: the conversion settings changed; the cache was reset (exit %d)",
                 inx_site_name(site), WIFEXITED(status) ? WEXITSTATUS(status) : -1);
}

static int inx_post_config(apr_pool_t *pconf, apr_pool_t *plog, apr_pool_t *ptemp, server_rec *s)
{
    server_rec *sv;
    const char *user = ap_unixd_config.user_name;
    (void)pconf;
    (void)plog;
    /* The first pass at start-up only checks the configuration. */
    if (ap_state_query(AP_SQ_MAIN_STATE) == AP_SQ_MS_CREATE_PRE_CONFIG)
        return OK;
    for (sv = s; sv; sv = sv->next) {
        inx_srv_conf *sc = ap_get_module_config(sv->module_config, &imagenext_module);
        char *err = NULL;
        server_rec *prev;
        int seen = 0;
        if (!sc->site)
            continue;
        /* Virtual hosts sharing the main server's configuration share its site. */
        for (prev = s; prev != sv; prev = prev->next) {
            inx_srv_conf *pc = ap_get_module_config(prev->module_config, &imagenext_module);
            if (pc->site && strcmp(inx_site_state_dir(pc->site), inx_site_state_dir(sc->site)) == 0) {
                seen = 1;
                break;
            }
        }
        if (seen)
            continue;
        if (inx_site_prepare(sc->site, user, &err) != 0) {
            ap_log_error(APLOG_MARK, APLOG_ERR, 0, sv,
                         "mod_imagenext: %s: cannot prepare %s: %s; serving originals until fixed",
                         server_label(ptemp, sv), inx_site_state_dir(sc->site), err ? err : "?");
            if (err)
                inx_string_free(err);
            continue;
        }
        if (inx_site_stale(sc->site))
            reset_stale(sv, sc->site);
        ap_log_error(APLOG_MARK, APLOG_INFO, 0, sv, "mod_imagenext %s: site %s: root %s, cache %s, state %s",
                     inx_version(), inx_site_name(sc->site), inx_site_root(sc->site), inx_site_cache_dir(sc->site),
                     inx_site_state_dir(sc->site));
    }
    return OK;
}

/* ---- after the response --------------------------------------------------- */

/* Starts the converter detached after the response (inx_spawn.h), never waiting for it. */
static apr_status_t spawn_converter(void *data)
{
    inx_spawn *sp = data;
    char *const argv[] = {(char *)INX_CONVERTER, (char *)"--config", (char *)sp->effective, (char *)"--",
                          (char *)sp->file, NULL};
    char *const envp[] = {(char *)"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                          (char *)"LC_ALL=C", NULL};
    int rc;

    if (!inx_site_before_spawn(sp->site))
        return APR_SUCCESS;
    if (access(INX_CONVERTER, X_OK) != 0) {
        char what[512];
        snprintf(what, sizeof(what), "%s: %s", INX_CONVERTER, strerror(errno));
        inx_site_log_spawn_failed(sp->site, what);
        return APR_SUCCESS;
    }
    rc = inx_spawn_detached(INX_CONVERTER, argv, envp, inx_max_fd());
    if (rc != 0) {
        char what[256];
        snprintf(what, sizeof(what), "fork: %s", rc == -1 ? strerror(errno) : "the second fork failed");
        inx_site_log_spawn_failed(sp->site, what);
    }
    return APR_SUCCESS;
}

/* ---- requests ------------------------------------------------------------- */

static apr_status_t free_decision(void *d)
{
    inx_decision_free(d);
    return APR_SUCCESS;
}

/* The headers and the log note the decision calls for (built by imagenext-ffi). */
static void decision_headers(request_rec *r, const inx_decision *d)
{
    const char *name, *value;
    int merge = 0;
    size_t i;
    for (i = 0; inx_decision_header(d, i, &name, &value, &merge); i++) {
        if (merge)
            apr_table_mergen(r->headers_out, name, value);
        else
            apr_table_set(r->headers_out, name, value);
    }
    apr_table_set(r->subprocess_env, "IMAGENEXT", d->note);
}

/* Starts the converter for the original once the response has been sent: the
 * cleanup runs when Apache destroys the request pool, after the response has been
 * written to the client. Call before r->filename is replaced by a variant's path. */
static void convert_after(request_rec *r, const inx_site *site)
{
    inx_spawn *sp = apr_pcalloc(r->pool, sizeof(*sp));
    sp->site = site;
    sp->effective = inx_site_effective_path(site);
    sp->file = apr_pstrdup(r->pool, r->filename);
    apr_pool_cleanup_register(r->pool, sp, spawn_converter, apr_pool_cleanup_null);
}

static int inx_fixups(request_rec *r)
{
    inx_dir_conf *dc = ap_get_module_config(r->per_dir_config, &imagenext_module);
    inx_srv_conf *sc = ap_get_module_config(r->server->module_config, &imagenext_module);
    const inx_site *site;
    inx_decision *d;
    inx_request v;

    /* Only GET/HEAD of an image Apache serves as a static file: not PHP, CGI, FastCGI, a proxy
     * (decided by imagenext-ffi from these fields). */
    v.enabled = dc ? dc->enabled : -1;
    v.subrequest = r->main != NULL;
    v.method_get = r->method_number == M_GET;
    v.proxyreq = r->proxyreq;
    v.handler = r->handler;
    v.regular_file = r->finfo.filetype == APR_REG;
    v.path_info = r->path_info;
    v.filename = r->filename;
    if (!inx_request_eligible(&v, sc->site))
        return DECLINED;

    site = sc->site;
    if (!site) {
        if (!sc->warned) {
            sc->warned = 1;
            ap_log_rerror(APLOG_MARK, APLOG_WARNING, 0, r,
                          "mod_imagenext: `ImageNext On` is set for %s, but not in its virtual host: add "
                          "`ImageNext On` (or settings) to the virtual host so its directories are prepared at "
                          "start-up; serving originals",
                          r->filename);
        }
        return DECLINED;
    }
    if (dc->local) {
        char *err = NULL;
        const inx_site *derived = inx_site_derive(site, pair_args(r->pool, dc->pairs), dc->pairs->nelts, &err);
        if (!derived) {
            ap_log_rerror(APLOG_MARK, APLOG_ALERT, 0, r, "mod_imagenext: invalid settings in .htaccess: %s",
                          err ? err : "?");
            if (err)
                inx_string_free(err);
            return HTTP_INTERNAL_SERVER_ERROR;
        }
        site = derived;
        if (!inx_site_handles(site, r->filename))
            return DECLINED;
    }

    d = inx_decide(site, r->filename, apr_table_get(r->headers_in, "Accept"));
    apr_pool_cleanup_register(r->pool, d, free_decision, apr_pool_cleanup_null);

    switch (d->action) {
    case INX_BAD_PATH:
        return HTTP_BAD_REQUEST;
    case INX_PASS:
    case INX_NOT_FOUND:
        decision_headers(r, d);
        return DECLINED;
    case INX_VARIANT: {
        apr_file_t *fd = NULL;
        apr_os_file_t osfd = -1;
        if (apr_file_open(&fd, d->variant_path, APR_FOPEN_READ | APR_FOPEN_BINARY | APR_FOPEN_SENDFILE_ENABLED,
                          APR_OS_DEFAULT, r->pool) == APR_SUCCESS)
            apr_os_file_get(&osfd, fd);
        apr_finfo_t fi;
        if (fd && apr_file_info_get(&fi, APR_FINFO_NORM, fd) != APR_SUCCESS)
            osfd = -1; /* cannot happen after a successful open; send the original */
        if (inx_decision_verify_fd(d, osfd)) {
            inx_req *rq = apr_pcalloc(r->pool, sizeof(*rq));
            rq->variant = fd;
            ap_set_module_config(r->request_config, &imagenext_module, rq);
            /* Another wanted format is not known yet: convert after this response too
             * (before r->filename becomes the variant's path). */
            if (d->convert)
                convert_after(r, site);
            r->filename = apr_pstrdup(r->pool, d->variant_path);
            r->finfo = fi;
            ap_set_content_type(r, d->content_type);
            r->handler = INX_HANDLER;
            decision_headers(r, d);
            return OK;
        }
        if (fd)
            apr_file_close(fd);
        /* Not current: d now says "original, convert". */
        break;
    }
    default:
        break;
    }

    if (d->action == INX_ORIGINAL) {
        decision_headers(r, d);
        if (d->convert)
            convert_after(r, site);
    }
    return DECLINED;
}

/* Sends the opened variant like the default handler sends a file. */
static int inx_handler(request_rec *r)
{
    inx_req *rq;
    conn_rec *c = r->connection;
    apr_bucket_brigade *bb;
    apr_status_t rv;
    int status;

    if (!r->handler || strcmp(r->handler, INX_HANDLER) != 0)
        return DECLINED;
    rq = ap_get_module_config(r->request_config, &imagenext_module);
    if (!rq || !rq->variant)
        return DECLINED;
    if (r->method_number != M_GET) {
        r->allowed = AP_METHOD_BIT << M_GET;
        return HTTP_METHOD_NOT_ALLOWED;
    }
    ap_update_mtime(r, r->finfo.mtime);
    ap_set_last_modified(r);
    ap_set_etag(r);
    ap_set_content_length(r, r->finfo.size);
    if ((status = ap_meets_conditions(r)) != OK) {
        apr_file_close(rq->variant);
        return status;
    }
    bb = apr_brigade_create(r->pool, c->bucket_alloc);
    apr_brigade_insert_file(bb, rq->variant, 0, r->finfo.size, r->pool);
    APR_BRIGADE_INSERT_TAIL(bb, apr_bucket_eos_create(c->bucket_alloc));
    rv = ap_pass_brigade(r->output_filters, bb);
    if (rv == APR_SUCCESS || r->status != HTTP_OK || c->aborted)
        return OK;
    return AP_FILTER_ERROR;
}

static void register_hooks(apr_pool_t *p)
{
    (void)p;
    ap_hook_check_config(inx_check_config, NULL, NULL, APR_HOOK_MIDDLE);
    ap_hook_post_config(inx_post_config, NULL, NULL, APR_HOOK_MIDDLE);
    /* Last: after mod_rewrite and the others have settled r->filename and r->handler. */
    ap_hook_fixups(inx_fixups, NULL, NULL, APR_HOOK_LAST);
    ap_hook_handler(inx_handler, NULL, NULL, APR_HOOK_FIRST);
}

module AP_MODULE_DECLARE_DATA imagenext_module = {
    STANDARD20_MODULE_STUFF,
    create_dir_conf,
    merge_dir_conf,
    create_srv_conf,
    merge_srv_conf,
    inx_cmds,
    register_hooks
};
