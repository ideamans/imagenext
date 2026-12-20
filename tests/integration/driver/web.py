"""HTTP client, processes, and the web servers the forms run under (nginx, Apache, IIS, a scripted origin)."""

import email.utils
import http.client
import http.server
import os
import signal
import socket
import subprocess
import threading
import time

from . import plat

ACCEPT = {
    'chrome': 'image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8',
    'safari': 'image/webp,image/avif,image/jxl,image/heic,image/heic-sequence,video/*;q=0.8,image/png,'
              'image/svg+xml,image/*;q=0.8,*/*;q=0.5',
    'firefox': 'image/avif,image/webp,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5',
    'old': 'image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5',
    'webp-only': 'image/webp,*/*',
    'avif-q0': 'image/avif;q=0,image/webp,*/*',
    'webp-q0': 'image/webp;q=0,*/*',
    'none': None,
}


class Response:
    def __init__(self, status, headers, body):
        self.status = status
        self.headers = headers  # lower-case name -> list of values
        self.body = body

    def h(self, name):
        v = self.headers.get(name.lower())
        return ', '.join(v) if v else None


def request(port, path, accept='chrome', method='GET', headers=None, timeout=30):
    """One request with the path sent exactly as given (no normalisation).

    IIS answers 500 from ASP.NET for a moment while applicationHost.config is reloaded, which the parallel
    scenarios do whenever they add or delete a site: such an answer is asked again (up to 2 s). A 500 that
    comes from the rules themselves stays and still fails the step."""
    for _ in range(5):
        r = _request(port, path, accept, method, headers, timeout)
        if not (r.status == 500 and r.h('x-powered-by') == 'ASP.NET'):
            return r
        time.sleep(0.5)
    return r


def _request(port, path, accept, method, headers, timeout):
    conn = http.client.HTTPConnection('127.0.0.1', port, timeout=timeout)
    h = {'Host': 'localhost', 'Connection': 'close', 'User-Agent': 'imagenext-integration'}
    a = ACCEPT.get(accept, accept)
    if a is not None:
        h['Accept'] = a
    h.update(headers or {})
    conn.putrequest(method, path, skip_host=True, skip_accept_encoding=True)
    for k, v in h.items():
        conn.putheader(k, v)
    conn.endheaders()
    r = conn.getresponse()
    body = r.read()
    hdrs = {}
    for k, v in r.getheaders():
        hdrs.setdefault(k.lower(), []).append(v)
    conn.close()
    return Response(r.status, hdrs, body)


def wait_port(port, proc=None, timeout=30):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if proc is not None and proc.poll() is not None:
            return False
        try:
            socket.create_connection(('127.0.0.1', port), timeout=0.5).close()
            return True
        except OSError:
            time.sleep(0.05)
    return False


def poll(cond, timeout=60, interval=0.05):
    """Calls cond() until it is truthy or the timeout passes; returns its last value."""
    end = time.monotonic() + timeout
    while True:
        v = cond()
        if v or time.monotonic() >= end:
            return v
        time.sleep(interval)


class Proc:
    """A child process whose output goes to a log file."""

    def __init__(self, args, log, env=None, user=None, cwd=None):
        self.args = args
        self.log = log
        self.f = open(log, 'ab')
        kw = {}
        if user and plat.IS_ROOT:
            kw['user'] = user
            import pwd
            kw['group'] = pwd.getpwnam(user).pw_gid
            kw['extra_groups'] = []
        if plat.IS_WINDOWS:
            kw['creationflags'] = subprocess.CREATE_NEW_PROCESS_GROUP
        else:
            kw['start_new_session'] = True
        self.p = subprocess.Popen(args, stdout=self.f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                  env=env, cwd=cwd, **kw)

    @property
    def pid(self):
        return self.p.pid

    def alive(self):
        return self.p.poll() is None

    def stop(self, sig=None, timeout=15):
        if self.p.poll() is None:
            try:
                if plat.IS_WINDOWS:
                    # Ctrl+Break, not TerminateProcess: the programs finish the conversion in progress
                    # (files first, then the record) as on SIGTERM; a hard kill between the two left a
                    # variant without its record (replace-same-time). After `timeout`, kill() below.
                    self.p.send_signal(sig or signal.CTRL_BREAK_EVENT)
                else:
                    self.p.send_signal(sig or signal.SIGTERM)
            except OSError:
                pass
            try:
                self.p.wait(timeout)
            except subprocess.TimeoutExpired:
                self.kill()
        self.f.close()
        return self.p.returncode

    def kill(self):
        """kill -9 (TerminateProcess on Windows)."""
        try:
            self.p.kill()
        except OSError:
            pass
        self.p.wait(15)


def run(args, log, user=None, env=None, timeout=300, cwd=None):
    """Runs a command to completion, appends its output to log, returns (exit code, output)."""
    kw = {}
    if user and plat.IS_ROOT:
        import pwd
        kw.update(user=user, group=pwd.getpwnam(user).pw_gid, extra_groups=[])
    r = subprocess.run(args, capture_output=True, env=env, timeout=timeout, cwd=cwd, **kw)
    out = (r.stdout + r.stderr).decode('utf-8', 'replace')
    with open(log, 'a', encoding='utf-8') as f:
        f.write('$ %s\n%s[exit %d]\n' % (' '.join(str(a) for a in args), out, r.returncode))
    return r.returncode, out


# --- nginx -----------------------------------------------------------------------------------------------------------

def nginx_conf(site, port, server_body, module=None, http_extra=''):
    d = os.path.join(site.dir, 'nginx')
    os.makedirs(os.path.join(d, 'tmp'), exist_ok=True)
    user = plat.web_user()
    lines = []
    if module:
        lines.append('load_module %s;' % module)
    lines += [
        'daemon off;', 'master_process on;', 'worker_processes 2;',
        'pid %s/nginx.pid;' % d,
        'error_log %s/nginx-error.log %s;' % (site.logs, os.environ.get('INX_IT_NGINX_LOG') or 'notice'),
    ]
    if user:
        lines.append('user %s;' % user)
    t = os.path.join(d, 'tmp')
    lines += [
        'events { worker_connections 256; }',
        'http {',
        '  types { image/jpeg jpg jpeg; image/png png; image/gif gif; image/webp webp; image/avif avif; '
        'text/plain txt; text/html html; }',
        '  default_type application/octet-stream;',
        '  access_log off;',
        '  client_body_temp_path %s/body; proxy_temp_path %s/proxy; fastcgi_temp_path %s/fastcgi;' % (t, t, t),
        '  uwsgi_temp_path %s/uwsgi; scgi_temp_path %s/scgi;' % (t, t),
        http_extra,
        '  server {',
        '    listen 127.0.0.1:%d;' % port,
        '    server_name localhost;',
        '    root %s;' % site.root,
        server_body,
        '  }',
        '}',
    ]
    conf = os.path.join(d, 'nginx.conf')
    with open(conf, 'w') as f:
        f.write('\n'.join(lines) + '\n')
    return conf


class NginxServer:
    def __init__(self, site, port, server_body, module=None):
        self.site, self.port = site, port
        self.n = plat.Nginx()
        self.conf = nginx_conf(site, port, server_body, module)
        self.proc = None

    def start(self):
        args = [self.n.bin, '-p', os.path.dirname(self.conf), '-c', self.conf]
        if self.n.has_e:
            args += ['-e', os.path.join(self.site.logs, 'nginx-startup.log')]
        self.proc = Proc(args, os.path.join(self.site.logs, 'nginx.out'))
        if not wait_port(self.port, self.proc.p):
            raise RuntimeError('nginx did not start:\n' + self.site.read_logs())

    def stop(self):
        if self.proc:
            self.proc.stop(signal.SIGQUIT if not plat.IS_WINDOWS else None)
            self.proc = None


# --- Apache ----------------------------------------------------------------------------------------------------------

class ApacheServer:
    def __init__(self, site, port, vhost, modules=(), mpm='event', extra_load=(), allow_override='None'):
        self.site, self.port = site, port
        self.a = plat.Apache()
        d = os.path.join(site.dir, 'apache')
        os.makedirs(d, exist_ok=True)
        self.dir = d
        user = plat.web_user()
        need = ['mpm_' + mpm, 'authz_core', 'authz_host', 'mime', 'rewrite', 'headers', 'dir', 'alias', 'unixd', 'env']
        need += [m for m in modules if m not in need]
        lines = ['ServerRoot "%s"' % d, 'Listen 127.0.0.1:%d' % port, 'PidFile %s/httpd.pid' % d,
                 'DefaultRuntimeDir %s' % d, 'ErrorLog %s/apache-error.log' % site.logs, 'LogLevel warn',
                 'ServerName localhost']
        lines += self.a.load_lines(need)
        lines += list(extra_load)
        if user:
            lines += ['User %s' % user, 'Group %s' % user]
        lines += [
            'TypesConfig /dev/null',
            'AddType image/jpeg .jpg .jpeg', 'AddType image/png .png', 'AddType image/gif .gif',
            'AddType image/webp .webp', 'AddType image/avif .avif', 'AddType text/plain .txt',
            'DocumentRoot "%s"' % site.root,
            '<Directory />', '  AllowOverride None', '  Require all denied', '</Directory>',
            '<Directory "%s">' % site.root, '  AllowOverride %s' % allow_override, '  Options FollowSymLinks',
            '  Require all granted', '</Directory>',
            vhost,
        ]
        self.conf = os.path.join(d, 'httpd.conf')
        with open(self.conf, 'w') as f:
            f.write('\n'.join(lines) + '\n')
        self.proc = None

    def start(self):
        self.proc = Proc([self.a.bin, '-f', self.conf, '-DFOREGROUND'], os.path.join(self.site.logs, 'apache.out'),
                         env=plat.apache_env())
        if not wait_port(self.port, self.proc.p):
            raise RuntimeError('Apache did not start:\n' + self.site.read_logs())

    def stop(self):
        if self.proc:
            self.proc.stop(signal.SIGTERM)
            self.proc = None


# --- the scripted origin of the proxy mode ---------------------------------------------------------------------------

class Origin:
    """A small origin web server over a directory: ETag, Last-Modified, exact-match conditional requests (as
    nginx), 404 for missing files, 403 below protected directories."""

    def __init__(self, root, protect=()):
        origin = self

        class H(http.server.BaseHTTPRequestHandler):
            protocol_version = 'HTTP/1.1'

            def log_message(self, *a):
                pass

            def do_HEAD(self):
                self.do_GET(head=True)

            def do_GET(self, head=False):
                origin.requests += 1
                from urllib.parse import unquote, urlsplit
                path = unquote(urlsplit(self.path).path)
                rel = path.lstrip('/')
                if '..' in rel.split('/'):
                    return self.send(400, b'bad')
                if any(rel == p or rel.startswith(p.rstrip('/') + '/') for p in protect):
                    return self.send(403, b'forbidden')
                f = os.path.join(root, *rel.split('/'))
                if not rel or not os.path.isfile(f):
                    return self.send(404, b'not found')
                st = os.stat(f)
                etag = '"%x-%x"' % (st.st_size, st.st_mtime_ns)
                lm = email.utils.formatdate(st.st_mtime, usegmt=True)
                inm, ims = self.headers.get('If-None-Match'), self.headers.get('If-Modified-Since')
                if (inm is not None and inm == etag) or (inm is None and ims is not None and ims == lm):
                    return self.send(304, b'', {'ETag': etag, 'Last-Modified': lm})
                with open(f, 'rb') as fh:
                    data = fh.read()
                ext = rel.rsplit('.', 1)[-1].lower()
                ct = {'jpg': 'image/jpeg', 'jpeg': 'image/jpeg', 'png': 'image/png', 'gif': 'image/gif',
                      'txt': 'text/plain'}.get(ext, 'application/octet-stream')
                self.send(200, data, {'ETag': etag, 'Last-Modified': lm, 'Content-Type': ct}, head)

            def send(self, code, body, headers=None, head=False):
                self.send_response(code)
                for k, v in (headers or {}).items():
                    self.send_header(k, v)
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                if not head:
                    self.wfile.write(body)

        class S(http.server.ThreadingHTTPServer):
            daemon_threads = True

            def handle_error(self, request, client_address):
                pass  # clients (the proxy) closing early

        self.requests = 0
        self.httpd = S(('127.0.0.1', 0), H)
        self.port = self.httpd.server_address[1]
        self.t = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.t.start()

    def stop(self):
        self.httpd.shutdown()
        self.httpd.server_close()
