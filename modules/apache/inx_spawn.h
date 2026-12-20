/*
 * inx_spawn.h - starting the bundled converter detached, without Apache (tests/test_spawn.c runs it for real).
 *
 * fork, fork again, setsid, exec. The first child exits at once and is reaped here, so nothing is left
 * behind (no zombie) and the converter is not a child of Apache: a restart does not interrupt it. Only
 * async-signal-safe calls between fork and exec (event and worker MPMs fork from a thread): everything is
 * prepared by the caller.
 */
#ifndef INX_SPAWN_H
#define INX_SPAWN_H

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <string.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>
#if defined(__linux__)
#include <sys/syscall.h>
#endif

static void inx_reset_signals(void)
{
    static const int sigs[] = {SIGPIPE, SIGCHLD, SIGHUP, SIGTERM, SIGINT, SIGQUIT, SIGUSR1, SIGUSR2, SIGALRM,
#ifdef SIGWINCH
                               SIGWINCH,
#endif
                               SIGXFSZ};
    struct sigaction sa;
    sigset_t none;
    size_t i;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = SIG_DFL;
    for (i = 0; i < sizeof(sigs) / sizeof(sigs[0]); i++)
        sigaction(sigs[i], &sa, NULL);
    sigemptyset(&none);
    sigprocmask(SIG_SETMASK, &none, NULL);
}

static void inx_close_from(int lowfd, long maxfd)
{
    long fd;
#if defined(__linux__) && defined(SYS_close_range)
    if (syscall(SYS_close_range, (unsigned)lowfd, ~0U, 0) == 0)
        return;
#elif defined(__FreeBSD__)
    closefrom(lowfd);
    return;
#endif
    for (fd = lowfd; fd < maxfd; fd++)
        close((int)fd);
}

/* The highest descriptor worth closing (bounded: a huge RLIMIT_NOFILE would make the loop slow). */
static long inx_max_fd(void)
{
    long maxfd = sysconf(_SC_OPEN_MAX);
    return (maxfd < 0 || maxfd > 65536) ? 65536 : maxfd;
}

/*
 * Starts `program` detached with stdin and stdout on /dev/null, stderr kept (the error log), no other
 * descriptors, default signal handlers and an empty mask, in a new session. Returns 0; -1 when the first
 * fork failed (errno set); -2 when the second fork failed.
 */
static int inx_spawn_detached(const char *program, char *const argv[], char *const envp[], long maxfd)
{
    pid_t pid;
    int status = 0;

    pid = fork();
    if (pid == 0) {
        pid_t pid2 = fork();
        int nul;
        if (pid2 != 0)
            _exit(pid2 < 0 ? 1 : 0);
        setsid();
        inx_reset_signals();
        nul = open("/dev/null", O_RDWR);
        if (nul >= 0) {
            dup2(nul, 0);
            dup2(nul, 1);
            if (nul > 2)
                close(nul);
        }
        inx_close_from(3, maxfd);
        execve(program, argv, envp);
        _exit(127);
    }
    if (pid < 0)
        return -1;
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR)
        ;
    return (WIFEXITED(status) && WEXITSTATUS(status) != 0) ? -2 : 0;
}

#endif /* INX_SPAWN_H */
