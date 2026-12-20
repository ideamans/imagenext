/* inx_spawn.h run for real: the converter (here /bin/sh) is detached, in its own session, with clean
 * descriptors and environment. make -C modules/apache test */
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include "../inx_spawn.h"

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

static char report[16384];

/* The value of `key=` in the report, or "" (copied into a static buffer). */
static const char *field(const char *key)
{
    static char v[256];
    char k[64];
    const char *p;
    size_t n = 0;
    snprintf(k, sizeof(k), "\n%s=", key);
    p = strstr(report, k);
    v[0] = '\0';
    if (!p)
        return v;
    p += strlen(k);
    while (p[n] && p[n] != '\n' && n < sizeof(v) - 1) {
        v[n] = p[n];
        n++;
    }
    v[n] = '\0';
    return v;
}

int main(void)
{
    char dir[PATH_MAX], out[PATH_MAX + 16], tmpl[PATH_MAX];
    const char *t = getenv("TMPDIR");
    int keep[2], i, rc, status;
    char script[2048];
    FILE *f;
    size_t n;

    snprintf(tmpl, sizeof(tmpl), "%s/inx-spawn-XXXXXX", t && *t ? t : "/tmp");
    if (!mkdtemp(tmpl))
        return 2;
    snprintf(dir, sizeof(dir), "%s", tmpl);
    snprintf(out, sizeof(out), "%s/report", dir);
    /* A descriptor Apache holds (a listening socket): must not reach the converter. */
    if (pipe(keep) != 0)
        return 2;
    snprintf(script, sizeof(script),
             "{ echo; echo \"pid=$$\"; echo \"ppid=$PPID\"; echo \"home=${HOME-unset}\"; echo \"lc=$LC_ALL\";"
             " if (: <&%d) 2>/dev/null; then echo inherited=yes; else echo inherited=no; fi;"
             " echo \"stdin=$(head -c 1 | wc -c | tr -d ' ')\";"
             " echo \"group=$(ps -o pgid= -p $$ 2>/dev/null | tr -d ' ')\";"
             " echo \"pipe=$(trap -p PIPE 2>/dev/null)\"; } > \"$1.tmp\"; echo done >> \"$1.tmp\"; mv \"$1.tmp\" \"$1\"",
             keep[0]);
    {
        char *const argv[] = {"/bin/sh", "-c", script, "sh", out, NULL};
        char *const envp[] = {"PATH=/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL=C", NULL};
        /* Apache ignores SIGPIPE; the converter must not inherit that. */
        signal(SIGPIPE, SIG_IGN);
        rc = inx_spawn_detached("/bin/sh", argv, envp, inx_max_fd());
    }
    CHECK(rc == 0);
    /* The intermediate child was reaped: no zombie, no child left. */
    CHECK(waitpid(-1, &status, WNOHANG) == -1 && errno == ECHILD);

    report[0] = '\n';
    for (i = 0; i < 2000; i++) {
        struct timespec ts = {0, 10 * 1000 * 1000};
        f = fopen(out, "r");
        if (f) {
            n = fread(report + 1, 1, sizeof(report) - 2, f);
            report[1 + n] = '\0';
            fclose(f);
            if (strstr(report, "done\n"))
                break;
        }
        nanosleep(&ts, NULL);
    }
    CHECK(strstr(report, "done\n") != NULL);
    {
        char me[32];
        snprintf(me, sizeof(me), "%d", (int)getpid());
        CHECK(strcmp(field("ppid"), me) != 0);
        CHECK(strcmp(field("home"), "unset") == 0);
        CHECK(strcmp(field("lc"), "C") == 0);
        CHECK(strcmp(field("inherited"), "no") == 0);
        CHECK(strcmp(field("stdin"), "0") == 0);
        if (*field("group")) {
            char pid[64];
            snprintf(pid, sizeof(pid), "%s", field("pid"));
            CHECK(strcmp(field("group"), pid) == 0);
        }
        CHECK(strstr(field("pipe"), "SIG_IGN") == NULL && strstr(field("pipe"), "''") == NULL);
    }
    {
        char *const argv[] = {"/nonexistent", NULL};
        char *const envp[] = {NULL};
        /* exec fails in the grandchild (127, unseen): the caller checks access() first. */
        CHECK(inx_spawn_detached("/nonexistent/imagenext-convert", argv, envp, 64) == 0);
    }
    printf("test_spawn: %d passed, %d failed\n", passed, failed);
    if (!failed) {
        char cmd[PATH_MAX + 16];
        snprintf(cmd, sizeof(cmd), "rm -rf '%.4000s'", dir);
        if (system(cmd) != 0)
            return 1;
    }
    return failed != 0;
}
