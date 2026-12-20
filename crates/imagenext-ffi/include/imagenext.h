/*
 * imagenext.h - C ABI of imagenext-ffi (libimagenext_ffi.a), for mod_imagenext.
 *
 * Written by hand from crates/imagenext-ffi/src/lib.rs; keep the two in step.
 * Every function is thread-safe and never unwinds into C. Strings returned in
 * `err` and by inx_check_value() are freed with inx_string_free(); everything else
 * is owned by the library (directives: forever; site strings: the site; decision
 * strings: the decision).
 */
#ifndef IMAGENEXT_H
#define IMAGENEXT_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ---- directives ------------------------------------------------------- */

typedef struct inx_directive {
    const char *name;   /* "ImageNextWebpQuality" */
    const char *key;    /* "webp.quality": pass it back with the value */
    int list;           /* takes several words (ImageNextExclude raw tmp) */
    int server_only;    /* paths, permissions, resources, records, logging: server config and virtual hosts only */
    const char *help;
} inx_directive;

size_t inx_directive_count(void);
const inx_directive *inx_directive_at(size_t i);
/* The directive of `key` ("webp.quality"), or NULL. */
const inx_directive *inx_directive_find(const char *key);

/* NULL when `value` is acceptable for `key`, else a message to free. */
char *inx_check_value(const char *key, const char *value);
void inx_string_free(char *s);

/* ---- sites -------------------------------------------------------------- */

typedef struct inx_site inx_site;

/* level: 0 error, 1 warn, 2 info, 3 debug. `line` is formatted (text or JSON). */
typedef void (*inx_log_fn)(void *ctx, int level, const char *line);

/*
 * paths: server-only settings (key, value, key, value, ...), npaths pairs;
 * pairs: every other setting in merge order (later wins), npairs pairs;
 * document_root: the default `root`; base: resolves relative paths (ServerRoot).
 * NULL + *err when invalid (the message configtest prints).
 */
inx_site *inx_site_new(const char *const *paths, size_t npaths,
                       const char *const *pairs, size_t npairs,
                       const char *document_root, const char *base,
                       inx_log_fn log, void *log_ctx, char **err);
void inx_site_free(inx_site *site);

/* The site with a request's merged settings (.htaccess at the document root).
 * Cached per process; owned by `base`. NULL + *err when invalid. */
const inx_site *inx_site_derive(const inx_site *base, const char *const *pairs, size_t npairs, char **err);

const char *inx_site_extensions(const inx_site *site);     /* "jpg jpeg png gif", lower case */
const char *inx_site_effective_path(const inx_site *site); /* <state_dir>/effective.toml */
const char *inx_site_name(const inx_site *site);           /* var-www-html */
const char *inx_site_root(const inx_site *site);
const char *inx_site_cache_dir(const inx_site *site);
const char *inx_site_state_dir(const inx_site *site);

/* Master, as root: create and hand over the site's directories to `user`, write
 * effective.toml, check the state directory. 0, or -1 + *err. */
int inx_site_prepare(const inx_site *site, const char *user, char **err);

/* 1 when the cache was built with other conversion settings: run the converter
 * with --reset-if-stale (as the Apache user) from the master. */
int inx_site_stale(const inx_site *site);

/* Before starting the converter: rewrite effective.toml if it differs.
 * 1: start it; 0: do not. */
int inx_site_before_spawn(const inx_site *site);
void inx_site_log_spawn_failed(const inx_site *site, const char *what);
void inx_site_flush_log(const inx_site *site);

/* ---- decisions ---------------------------------------------------------- */

#define INX_PASS      0
#define INX_VARIANT   1
#define INX_ORIGINAL  2
#define INX_NOT_FOUND 3
#define INX_BAD_PATH  4

typedef struct inx_decision {
    int action;                /* INX_* */
    int convert;               /* start the converter after the response (also after a variant) */
    int vary;                  /* send Vary: Accept */
    const char *variant_path;  /* INX_VARIANT: open and send this file */
    const char *content_type;  /* INX_VARIANT: image/webp, image/avif */
    const char *cache_control; /* or NULL */
    const char *debug_header;  /* X-Imagenext value, or NULL */
    const char *note;          /* %{IMAGENEXT}e: variant-webp, variant-avif, original, original-converting, pass */
} inx_decision;

/* `filename`: r->filename; `accept`: the Accept header or NULL. Never NULL. */
inx_decision *inx_decide(const inx_site *site, const char *filename, const char *accept);
/* 1: the opened variant (fd) is current. 0: the decision now says "original,
 * convert" (send the original instead). */
int inx_decision_verify_fd(inx_decision *decision, int fd);

/* Response header `i` (0, 1, ... until it returns 0) the decision calls for: Vary: Accept (*merge = 1:
 * merge into an existing Vary), Cache-Control, X-Imagenext. Set them as they come. */
int inx_decision_header(const inx_decision *decision, size_t i, const char **name, const char **value,
                        int *merge);
void inx_decision_free(inx_decision *decision);

/* ---- request filtering (the module passes request_rec fields, decides nothing) ---- */

/* `ImageNext On|Off` merge: -1 unset, 0 Off, 1 On; `add` (the directory) overrides `base`. */
int inx_merge_enabled(int base, int add);

/* 1 when `filename`'s extension is one of the site's `extensions` (site NULL: jpg jpeg png gif). */
int inx_site_handles(const inx_site *site, const char *filename);

typedef struct inx_request {
    int enabled;           /* merged `ImageNext`: 1 On */
    int subrequest;        /* r->main != NULL */
    int method_get;        /* r->method_number == M_GET (HEAD too) */
    int proxyreq;          /* r->proxyreq */
    const char *handler;   /* r->handler or NULL */
    int regular_file;      /* r->finfo.filetype == APR_REG */
    const char *path_info; /* r->path_info or NULL */
    const char *filename;  /* r->filename or NULL */
} inx_request;

/* 1 when the module decides for this request (GET/HEAD of an image Apache serves as a static file,
 * main request, enabled); site NULL: the default extensions. */
int inx_request_eligible(const inx_request *req, const inx_site *site);

/* 1 when settings other than `ImageNext On|Off` may appear in the <Directory> / .htaccess of
 * `dir_path` (only the document root); dir_path or docroot NULL: 1. */
int inx_settings_allowed_in(const char *docroot, const char *dir_path);

/* The web server's log level for an image/next level (0 error .. 3 debug). */
int inx_log_level(int level, int err, int warning, int info, int debug);

const char *inx_version(void);

#ifdef __cplusplus
}
#endif
#endif /* IMAGENEXT_H */
