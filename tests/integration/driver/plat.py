"""What this machine has: the OS, the web servers and their modules, the user they run as."""

import glob
import os
import platform
import shutil
import socket
import tempfile
import threading
import subprocess
import sys

OS = {'linux': 'linux', 'darwin': 'macos', 'freebsd': 'freebsd', 'win32': 'windows'}.get(
    sys.platform if not sys.platform.startswith('freebsd') else 'freebsd', sys.platform)
IS_WINDOWS = OS == 'windows'
ARCH = {'x86_64': 'amd64', 'amd64': 'amd64', 'aarch64': 'arm64', 'arm64': 'arm64'}.get(
    platform.machine().lower(), platform.machine().lower())
IS_ROOT = (not IS_WINDOWS) and os.geteuid() == 0
EXE = '.exe' if IS_WINDOWS else ''


def which(*names, extra=()):
    for n in names:
        p = shutil.which(n)
        if p:
            return p
        for d in extra:
            c = os.path.join(d, n)
            if os.path.isfile(c) and os.access(c, os.X_OK):
                return c
    return None


SBIN = ('/usr/sbin', '/usr/local/sbin', '/opt/homebrew/bin', '/opt/homebrew/sbin', '/usr/local/bin')


def web_user():
    """The user web servers and image/next run as (only meaningful when we are root)."""
    if not IS_ROOT:
        return None
    import pwd
    for u in ('www-data', 'apache', 'www', 'nginx'):
        try:
            pwd.getpwnam(u)
            return u
        except KeyError:
            pass
    return None


_ports_lock = threading.Lock()
_ports_given = set()
# Runs one after another on one machine continue where the last one stopped: IIS keeps a deleted site's
# mapping for a moment, so a site re-created on the same port could serve the previous run's files.
_PORT_FILE = os.path.join(tempfile.gettempdir(), 'imagenext-it-next-port')


def _first_port():
    try:
        with open(_PORT_FILE) as f:
            p = int(f.read().strip())
        if 20000 <= p < 32000:
            return p
    except (OSError, ValueError):
        pass
    return 20000 + (os.getpid() * 7) % 5000


_next_port = [_first_port()]


def free_port():
    """A port no other form of this run was given, outside the ephemeral ranges (Linux 32768-60999, Windows and
    macOS 49152-65535). Ports from bind(0) were reused: while a form restarted, its port was free for a moment and
    another scenario's server (or a client's source port) took it, so requests reached the wrong site."""
    with _ports_lock:
        while True:
            p = _next_port[0]
            _next_port[0] = 20000 + (p - 20000 + 1) % 12000
            if p in _ports_given:
                continue
            s = socket.socket()
            try:
                s.bind(('127.0.0.1', p))
            except OSError:
                continue
            finally:
                s.close()
            _ports_given.add(p)
            try:
                with open(_PORT_FILE, 'w') as f:
                    f.write(str(_next_port[0]))
            except OSError:
                pass
            return p


class Nginx:
    def __init__(self):
        self.bin = os.environ.get('INX_NGINX') or which('nginx', extra=SBIN)
        self.version = None
        self.has_e = False
        if self.bin:
            out = subprocess.run([self.bin, '-V'], capture_output=True, text=True).stderr
            self.version = out.split('nginx/')[1].split()[0] if 'nginx/' in out else '?'
            v = tuple(int(x) for x in self.version.split('.')[:3] if x.isdigit())
            self.has_e = v >= (1, 19, 5)


class Apache:
    STATIC_NAMES = {}

    def __init__(self):
        self.bin = os.environ.get('INX_HTTPD') or which('apache2', 'httpd', extra=SBIN)
        self.modules_dir = None
        self.static = set()
        self.version = None
        if not self.bin:
            return
        env = apache_env()
        out = subprocess.run([self.bin, '-v'], capture_output=True, text=True, env=env).stdout
        self.version = out.split('Apache/')[1].split()[0] if 'Apache/' in out else '?'
        lst = subprocess.run([self.bin, '-l'], capture_output=True, text=True, env=env).stdout
        self.static = {line.strip()[:-2] for line in lst.splitlines() if line.strip().endswith('.c')}
        apxs = which('apxs', 'apxs2', extra=SBIN + ('/usr/bin',))
        cands = []
        if apxs:
            r = subprocess.run([apxs, '-q', 'LIBEXECDIR'], capture_output=True, text=True)
            if r.returncode == 0 and r.stdout.strip():
                cands.append(r.stdout.strip())
        cands += ['/usr/lib/apache2/modules', '/usr/lib64/httpd/modules', '/usr/lib/httpd/modules',
                  '/usr/local/libexec/apache24', '/opt/homebrew/lib/httpd/modules', '/usr/libexec/apache2']
        for c in cands:
            if os.path.isfile(os.path.join(c, 'mod_rewrite.so')):
                self.modules_dir = c
                break

    def load_lines(self, names):
        """LoadModule lines for the modules not compiled in. names: ['rewrite', 'headers', ...]."""
        out = []
        for n in names:
            if 'mod_%s' % n in self.static:
                continue
            path = os.path.join(self.modules_dir, 'mod_%s.so' % n)
            if not os.path.isfile(path):
                if n in ('unixd', 'authz_core', 'mpm_event', 'mpm_prefork'):
                    # FreeBSD and macOS name / build some of these differently; fail loudly elsewhere
                    pass
                raise RuntimeError('Apache module mod_%s not found in %s' % (n, self.modules_dir))
            out.append('LoadModule %s_module %s' % (n, path))
        return out

    def php_module(self):
        if not self.modules_dir:
            return None
        for p in sorted(glob.glob(os.path.join(self.modules_dir, 'libphp*.so'))):
            name = 'php7_module' if 'libphp7' in p else 'php_module'
            return name, p
        return None


def apache_env():
    env = dict(os.environ)
    # Debian's apache2 refuses to start without these when its envvars file is not sourced
    env.setdefault('APACHE_RUN_DIR', '/tmp')
    env.setdefault('APACHE_LOCK_DIR', '/tmp')
    env.setdefault('APACHE_LOG_DIR', '/tmp')
    return env


def php_fpm():
    if os.environ.get('INX_PHP_FPM'):
        return os.environ['INX_PHP_FPM']
    c = sorted(glob.glob('/usr/sbin/php-fpm*')) + sorted(glob.glob('/usr/local/sbin/php-fpm*'))
    return c[0] if c else which('php-fpm')


def php_cli():
    return os.environ.get('INX_PHP') or which('php', *['php8.%d' % i for i in range(4, -1, -1)], extra=SBIN)


def describe():
    n, a = Nginx(), Apache()
    return {
        'os': OS, 'arch': ARCH, 'root': IS_ROOT, 'web_user': web_user(),
        'nginx': n.version if n.bin else None, 'apache': a.version if a.bin else None,
        'php-fpm': php_fpm(), 'php': php_cli(),
    }
