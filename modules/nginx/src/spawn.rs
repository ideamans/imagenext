//! Starting the converter after a response: double fork + exec, detached.
//!
//! The worker forks a child that forks the converter and exits at once; the worker reaps that
//! child (a wait of a few hundred microseconds) and the converter, orphaned, is adopted by init,
//! so no zombie is ever left. SIGCHLD is blocked around it and the pending signal consumed, so
//! nginx's own SIGCHLD handler (which reaps and logs "unknown process exited") never sees our
//! child. Between fork and exec only async-signal-safe calls are made (everything is allocated
//! before the fork). The converter gets a new session, stdin/stdout on /dev/null, stderr on the
//! error log, no other descriptors (listening sockets must not outlive nginx), an empty signal
//! mask and `nice 10`.

use std::ffi::CStr;
use std::io;
use std::ptr;

const PATH_ENV: &CStr = c"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// `log_fd`: the converter's stderr (the error log), or -1 to keep this process's stderr. No nginx
/// here, so `tests-logic` runs it for real.
pub fn spawn_detached(program: &CStr, args: &[&CStr], log_fd: libc::c_int) -> io::Result<()> {
    unsafe {
        if libc::access(program.as_ptr(), libc::X_OK) != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut argv: Vec<*const libc::c_char> = args.iter().map(|a| a.as_ptr()).collect();
        argv.push(ptr::null());
        let envp: [*const libc::c_char; 2] = [PATH_ENV.as_ptr(), ptr::null()];

        let mut chld: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut chld);
        libc::sigaddset(&mut chld, libc::SIGCHLD);
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigprocmask(libc::SIG_BLOCK, &chld, &mut old);

        let pid = libc::fork();
        if pid == 0 {
            // The intermediate child.
            let pid2 = libc::fork();
            if pid2 != 0 {
                libc::_exit(if pid2 < 0 { 1 } else { 0 });
            }
            // The converter.
            libc::setsid();
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
            if null >= 0 {
                libc::dup2(null, 0);
                libc::dup2(null, 1);
            }
            if log_fd >= 0 && log_fd != 2 {
                libc::dup2(log_fd, 2);
            }
            close_from(3);
            let mut empty: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            libc::sigprocmask(libc::SIG_SETMASK, &empty, ptr::null_mut());
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            libc::execve(program.as_ptr(), argv.as_ptr(), envp.as_ptr());
            libc::_exit(127);
        }
        let result = if pid < 0 {
            Err(io::Error::last_os_error())
        } else {
            let mut status = 0;
            loop {
                let w = libc::waitpid(pid, &mut status, 0);
                if w >= 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    break;
                }
            }
            if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) != 0 {
                Err(io::Error::other("the second fork failed"))
            } else {
                Ok(())
            }
        };
        // Consume the SIGCHLD of the intermediate child before unblocking.
        consume_pending(&chld);
        libc::sigprocmask(libc::SIG_SETMASK, &old, ptr::null_mut());
        result
    }
}

/// Takes a pending `SIGCHLD` (blocked) off the process, so no handler ever sees it.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
unsafe fn consume_pending(chld: &libc::sigset_t) {
    let zero = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    while libc::sigtimedwait(chld, ptr::null_mut(), &zero) == libc::SIGCHLD {}
}

/// macOS has no `sigtimedwait` (the module is not built there; `tests-logic` runs this file).
#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
unsafe fn consume_pending(chld: &libc::sigset_t) {
    let mut pending: libc::sigset_t = std::mem::zeroed();
    if libc::sigpending(&mut pending) == 0 && libc::sigismember(&pending, libc::SIGCHLD) == 1 {
        let mut sig = 0;
        libc::sigwait(chld, &mut sig);
    }
}

/// Closes every descriptor from `low` up (async-signal-safe).
unsafe fn close_from(low: libc::c_int) {
    #[cfg(target_os = "linux")]
    {
        if libc::syscall(
            libc::SYS_close_range,
            low as libc::c_uint,
            libc::c_uint::MAX,
            0 as libc::c_uint,
        ) == 0
        {
            return;
        }
    }
    #[cfg(target_os = "freebsd")]
    {
        libc::closefrom(low);
        return;
    }
    #[allow(unreachable_code)]
    {
        let mut rl: libc::rlimit = std::mem::zeroed();
        let max = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 && rl.rlim_cur != libc::RLIM_INFINITY {
            (rl.rlim_cur as libc::c_int).min(1 << 20)
        } else {
            65536
        };
        let mut fd = low;
        while fd < max {
            libc::close(fd);
            fd += 1;
        }
    }
}

#[cfg(test)]
#[path = "spawn_tests.rs"]
mod tests;
