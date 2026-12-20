/*
 * The C ABI of imagenext-ffi as mod_imagenext sees it: compiled against include/imagenext.h and linked with
 * libimagenext_ffi.a, so a header out of step with src/lib.rs (a field moved, a type changed) fails here.
 *
 *   make -C modules/apache test FFI_LIB=<target>/debug/libimagenext_ffi.a
 */
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>

#include "imagenext.h"

static int failed, passed;
#define CHECK(cond)                                                                \
    do {                                                                           \
        if (cond) {                                                                \
            passed++;                                                              \
        } else {                                                                   \
            failed++;                                                              \
            fprintf(stderr, "%s:%d: FAIL %s\n", __FILE__, __LINE__, #cond);        \
        }                                                                          \
    } while (0)
static int streq(const char *a, const char *b)
{
    return a && b && strcmp(a, b) == 0;
}
#define STREQ(a, b) streq((a), (b))

static char tmp[PATH_MAX / 2];

static void path(char *out, const char *rel)
{
    snprintf(out, PATH_MAX, "%s/%s", tmp, rel);
}

static void write_file(const char *rel, size_t len, time_t mtime)
{
    char p[PATH_MAX];
    struct timeval tv[2];
    FILE *f;
    path(p, rel);
    f = fopen(p, "wb");
    while (len--)
        fputc('x', f);
    fclose(f);
    tv[0].tv_sec = tv[1].tv_sec = mtime;
    tv[0].tv_usec = tv[1].tv_usec = 0;
    utimes(p, tv);
}

static int lines;
static void count_lines(void *ctx, int level, const char *line)
{
    (void)level;
    (void)line;
    *(int *)ctx += 1;
}

static void directives(void)
{
    size_t i, n = inx_directive_count();
    int policy = 0, exclude = 0, cache = 0;
    CHECK(n > 10);
    CHECK(inx_directive_at(n) == NULL);
    for (i = 0; i < n; i++) {
        const inx_directive *d = inx_directive_at(i);
        CHECK(d && d->name && d->key && d->help && strncmp(d->name, "ImageNext", 9) == 0);
        if (STREQ(d->name, "ImageNextPolicy"))
            policy = STREQ(d->key, "policy") && !d->list && !d->server_only;
        if (STREQ(d->name, "ImageNextExclude"))
            exclude = d->list && !d->server_only;
        if (STREQ(d->name, "ImageNextCacheDir"))
            cache = d->server_only && !d->list;
    }
    CHECK(policy && exclude && cache);
    {
        char *e = inx_check_value("short_cache", "5 parsecs");
        CHECK(e && strlen(e) > 0);
        inx_string_free(e);
        CHECK(inx_check_value("exclude", "a/** b/**") == NULL);
    }
}

static void decisions(void)
{
    char root[PATH_MAX], cache[PATH_MAX], state[PATH_MAX], file[PATH_MAX], v[PATH_MAX];
    const char *paths[4];
    const char *pairs[] = {"min_free", "0", "records", "off", "short_cache", "5s", "long_cache", "1d",
                           "debug_header", "on", "policy", "webp", "extensions", "JPG png"};
    char *err = NULL;
    inx_site *s;
    inx_decision *d;
    int fd;

    path(root, "root");
    path(cache, "cache");
    path(state, "state");
    mkdir(root, 0755);
    path(file, "root/img");
    mkdir(file, 0755);
    write_file("root/img/a.jpg", 100, 1700000000);
    path(file, "root/img/a.jpg");
    paths[0] = "cache_dir";
    paths[1] = cache;
    paths[2] = "state_dir";
    paths[3] = state;

    s = inx_site_new(paths, 2, pairs, sizeof(pairs) / sizeof(pairs[0]) / 2, root, "/", count_lines, &lines, &err);
    CHECK(s != NULL);
    if (!s) {
        fprintf(stderr, "  %s\n", err ? err : "?");
        return;
    }
    CHECK(STREQ(inx_site_extensions(s), "jpg png"));
    CHECK(STREQ(inx_site_root(s), root));
    CHECK(STREQ(inx_site_cache_dir(s), cache));
    CHECK(STREQ(inx_site_state_dir(s), state));
    CHECK(inx_site_effective_path(s) && strstr(inx_site_effective_path(s), "/state/effective.toml"));
    CHECK(inx_site_prepare(s, NULL, &err) == 0);
    CHECK(access(inx_site_effective_path(s), R_OK) == 0);
    CHECK(inx_site_stale(s) == 0);
    CHECK(inx_site_before_spawn(s) == 1);

    d = inx_decide(s, file, "image/webp");
    CHECK(d->action == INX_ORIGINAL && d->convert == 1 && d->vary == 1);
    CHECK(d->variant_path == NULL && d->content_type == NULL);
    CHECK(STREQ(d->cache_control, "public, max-age=5"));
    CHECK(STREQ(d->debug_header, "original; reason=not-converted-yet; converting"));
    CHECK(STREQ(d->note, "original-converting"));
    inx_decision_free(d);

    path(v, "cache/img");
    mkdir(cache, 0755);
    mkdir(v, 0755);
    write_file("cache/img/a.jpg.webp", 10, 1700000000);
    path(v, "cache/img/a.jpg.webp");
    d = inx_decide(s, file, "image/avif,image/webp,*/*");
    CHECK(d->action == INX_VARIANT && d->convert == 0 && d->vary == 1);
    CHECK(STREQ(d->variant_path, v));
    CHECK(STREQ(d->content_type, "image/webp"));
    CHECK(STREQ(d->cache_control, "public, max-age=86400"));
    CHECK(STREQ(d->debug_header, "variant=webp"));
    CHECK(STREQ(d->note, "variant-webp"));
    fd = open(v, O_RDONLY);
    CHECK(inx_decision_verify_fd(d, fd) == 1);
    close(fd);
    {
        /* The headers mod_imagenext copies, in order (struct layout and strings across the ABI). */
        const char *name = NULL, *value = NULL;
        int merge = -1;
        CHECK(inx_decision_header(d, 0, &name, &value, &merge) == 1);
        CHECK(STREQ(name, "Vary") && STREQ(value, "Accept") && merge == 1);
        CHECK(inx_decision_header(d, 1, &name, &value, &merge) == 1);
        CHECK(STREQ(name, "Cache-Control") && STREQ(value, "public, max-age=86400") && merge == 0);
        CHECK(inx_decision_header(d, 2, &name, &value, &merge) == 1);
        CHECK(STREQ(name, "X-Imagenext") && STREQ(value, "variant=webp"));
        CHECK(inx_decision_header(d, 3, &name, &value, &merge) == 0);
    }
    inx_decision_free(d);

    /* Replaced between the decision and the open. */
    d = inx_decide(s, file, "image/webp");
    write_file("cache/img/a.jpg.webp", 10, 1700000005);
    fd = open(v, O_RDONLY);
    CHECK(inx_decision_verify_fd(d, fd) == 0);
    close(fd);
    CHECK(d->action == INX_ORIGINAL && d->convert == 1 && STREQ(d->cache_control, "public, max-age=5"));
    inx_decision_free(d);

    {
        /* Eligibility from request_rec fields, with this site's extensions (jpg jpeg png gif ...). */
        inx_request q;
        memset(&q, 0, sizeof(q));
        q.enabled = 1;
        q.method_get = 1;
        q.regular_file = 1;
        q.filename = file;
        CHECK(inx_request_eligible(&q, s) == 1);
        CHECK(inx_site_handles(s, file) == 1 && inx_site_handles(s, "/a.webp") == 0);
        q.handler = "default-handler";
        CHECK(inx_request_eligible(&q, s) == 1);
        q.handler = "proxy:fcgi://127.0.0.1:9000";
        CHECK(inx_request_eligible(&q, s) == 0);
        q.handler = NULL;
        q.path_info = "/x";
        CHECK(inx_request_eligible(&q, s) == 0);
        q.path_info = NULL;
        q.subrequest = 1;
        CHECK(inx_request_eligible(&q, NULL) == 0);
        q.subrequest = 0;
        q.method_get = 0;
        CHECK(inx_request_eligible(&q, NULL) == 0);
        CHECK(inx_merge_enabled(1, -1) == 1 && inx_merge_enabled(1, 0) == 0);
        CHECK(inx_settings_allowed_in("/var/www/", "/var/www") == 1);
        CHECK(inx_settings_allowed_in("/var/www", "/var/www/img") == 0);
        CHECK(inx_log_level(1, 3, 4, 6, 7) == 4);
        CHECK(inx_directive_find("webp.quality") && STREQ(inx_directive_find("webp.quality")->name,
                                                          "ImageNextWebpQuality"));
    }

    d = inx_decide(s, "/elsewhere/a.jpg", NULL);
    CHECK(d->action == INX_PASS && STREQ(d->note, "pass"));
    inx_decision_free(d);
    path(v, "root/img/../img/a.jpg");
    d = inx_decide(s, v, "image/webp");
    CHECK(d->action == INX_BAD_PATH);
    inx_decision_free(d);
    path(v, "root/img/none.jpg");
    d = inx_decide(s, v, "image/webp");
    CHECK(d->action == INX_NOT_FOUND);
    inx_decision_free(d);

    {
        const char *ht[] = {"policy", "avif"};
        const char *bad[] = {"jobs", "x"};
        const inx_site *a = inx_site_derive(s, ht, 1, &err);
        CHECK(a != NULL && a == inx_site_derive(s, ht, 1, &err));
        CHECK(inx_site_derive(s, bad, 1, &err) == NULL && err != NULL);
        inx_string_free(err);
        err = NULL;
    }
    inx_site_log_spawn_failed(s, "test");
    CHECK(lines > 0);
    inx_site_flush_log(s);
    inx_site_free(s);

    /* Invalid settings: NULL and the message configtest prints. */
    {
        const char *bad[] = {"policy", "jpeg"};
        s = inx_site_new(paths, 2, bad, 1, root, "/", NULL, NULL, &err);
        CHECK(s == NULL && err && strstr(err, "ImageNextPolicy"));
        inx_string_free(err);
    }
}

int main(void)
{
    const char *t = getenv("TMPDIR");
    size_t n;
    snprintf(tmp, sizeof(tmp), "%s", t && *t ? t : "/tmp");
    for (n = strlen(tmp); n > 1 && tmp[n - 1] == '/'; n--)
        tmp[n - 1] = '\0';
    strncat(tmp, "/inx-ffi-XXXXXX", sizeof(tmp) - strlen(tmp) - 1);
    if (!mkdtemp(tmp)) {
        perror("mkdtemp");
        return 2;
    }
    CHECK(inx_version() && strstr(inx_version(), "cache layout"));
    directives();
    decisions();
    printf("test_ffi: %d passed, %d failed (%s)\n", passed, failed, tmp);
    if (!failed) {
        char cmd[PATH_MAX];
        snprintf(cmd, sizeof(cmd), "rm -rf '%s'", tmp);
        if (system(cmd) != 0)
            return 1;
    }
    return failed != 0;
}
