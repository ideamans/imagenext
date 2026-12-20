"""Adapters: each runs one form of image/next as an application on this machine (its config syntax, its web server,
its processes) and offers the same operations to the scenarios: start, reconfigure, settle, refused, logs."""

import os
import shutil
import signal
import time

from . import plat, web

POLICY_FORMATS = {'webp': ['webp'], 'avif': ['avif'], 'smallest': ['webp', 'avif']}


# --- settings in each form's syntax ----------------------------------------------------------------------------------

def toml_value(v):
    if isinstance(v, bool):
        return 'true' if v else 'false'
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, list):
        return '[' + ', '.join(toml_value(x) for x in v) + ']'
    return '"' + str(v).replace('\\', '\\\\').replace('"', '\\"') + '"'


def to_toml(settings):
    out, groups = [], []
    for k, v in settings.items():
        if isinstance(v, dict):
            groups.append((k, v))
        else:
            out.append('%s = %s' % (k, toml_value(v)))
    for g, kv in groups:
        out.append('[%s]' % g)
        out += ['%s = %s' % (k, toml_value(v)) for k, v in kv.items()]
    return '\n'.join(out) + '\n'


def word(v):
    if isinstance(v, bool):
        return 'on' if v else 'off'
    if isinstance(v, list):
        return ' '.join(str(x) for x in v)
    return str(v)


def camel(key):
    return ''.join(p[:1].upper() + p[1:] for p in key.split('_'))


def to_apache(settings):
    out = []
    for k, v in settings.items():
        if isinstance(v, dict):
            out += ['ImageNext%s%s %s' % (camel(k), camel(kk), word(vv)) for kk, vv in v.items()]
        else:
            out.append('ImageNext%s %s' % (camel(k), ('On' if v else 'Off') if isinstance(v, bool) else word(v)))
    return '\n'.join(out)


def to_nginx(settings):
    out = []
    for k, v in settings.items():
        if isinstance(v, dict):
            out.append('%s { %s }' % (k, ' '.join('%s %s;' % (kk, word(vv)) for kk, vv in v.items())))
        else:
            out.append('%s %s;' % (k, word(v)))
    return '\n      '.join(out)


def php_value(v):
    if isinstance(v, bool):
        return 'true' if v else 'false'
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, list):
        return '[' + ', '.join(php_value(x) for x in v) + ']'
    if isinstance(v, dict):
        return '[' + ', '.join("'%s' => %s" % (k, php_value(x)) for k, x in v.items()) + ']'
    return "'" + str(v).replace('\\', '\\\\').replace("'", "\\'") + "'"


def to_php(settings, token_line):
    body = ''.join("    '%s' => %s,\n" % (k, php_value(v)) for k, v in settings.items())
    return "<?php\nreturn [\n    " + token_line + "\n" + body + "];\n"


# --- the base adapter ------------------------------------------------------------------------------------------------

def same_time(a, b):
    """FileStat::same_time: nanoseconds only when both sides have them."""
    if a % 1_000_000_000 and b % 1_000_000_000:
        return a == b
    return a // 1_000_000_000 == b // 1_000_000_000


class Form:
    name = '?'
    family = '?'
    rules = False          # config-only: the web server's rules serve variants by existence
    cache_headers = True   # sends Cache-Control from short_cache / long_cache
    uses_records = True
    worker_lock = False

    def __init__(self, ctx, site, settings, records):
        self.ctx, self.site, self.records = ctx, site, records
        self.settings = dict(settings)
        self.port = plat.free_port()
        self.root = site.root
        self.cache_dir = os.path.join(site.dir, 'cache')
        self.state_dir = os.path.join(site.dir, 'state')
        self.user = plat.web_user()
        self.down = False

    # tags used by scenarios to adjust expectations
    @property
    def tags(self):
        t = [self.family, 'rules' if self.rules else 'dynamic', self.name, 'records-' + self.records, plat.OS]
        if self.records == 'auto' and self.uses_records:
            t.append('records')
        else:
            t.append('files-only')
        return t

    def full_settings(self):
        s = dict(self.settings)
        s['records'] = 'off' if self.records == 'off' else 'auto'
        return s

    def bin(self, name):
        return os.path.join(self.ctx.bins, name + plat.EXE)

    def original_path(self, rel):
        return os.path.join(self.root, *rel.split('/'))

    def variant_path(self, rel, fmt, mark=False):
        return os.path.join(self.cache_dir, *rel.split('/')) + '.' + fmt + ('.none' if mark else '')

    def formats(self):
        return POLICY_FORMATS[self.settings.get('policy', 'webp')]

    def current(self, rel):
        """Every wanted format of rel is done (a variant or a mark with the original's time)."""
        try:
            o = os.stat(self.original_path(rel)).st_mtime_ns
        except OSError:
            return False
        for f in self.formats():
            ok = False
            for mark in (False, True):
                try:
                    if same_time(os.stat(self.variant_path(rel, f, mark)).st_mtime_ns, o):
                        ok = True
                except OSError:
                    pass
            if not ok:
                return False
        return True

    def gone(self, rel):
        return not any(os.path.exists(self.variant_path(rel, f, m)) for f in ('webp', 'avif') for m in (False, True))

    def break_records(self):
        """records = "broken": garbage where the LMDB files go, before the form opens them."""
        d = os.path.join(self.state_dir, 'records')
        os.makedirs(d, exist_ok=True)
        for n in ('data.mdb', 'lock.mdb'):
            with open(os.path.join(d, n), 'wb') as f:
                f.write(b'\xab\xcd' * 8192)
        self.site.chown_tree(self.state_dir, self.user)

    def url(self, rel):
        from urllib.parse import quote
        return '/' + quote(rel)

    def cache_snapshot(self):
        out = {}
        for d in (self.cache_dir,):
            for dp, dn, fn in os.walk(d):
                for n in fn:
                    p = os.path.join(dp, n)
                    try:
                        st = os.stat(p)
                        out[p] = (st.st_mtime_ns, st.st_size)
                    except OSError:
                        pass
        return out

    # dynamic forms: requests start conversions; poll the files, asking again as a browser would
    def settle(self, rels, timeout):
        # originals deleted: the dynamic forms do not follow them (the proxy drops its copy on the origin's 404)
        pending = [r for r in rels if os.path.exists(os.path.join(self.site.root, *r.split('/')))]
        last = {}
        end = time.monotonic() + timeout
        while pending and time.monotonic() < end:
            pending = [r for r in pending if not self.current(r)]
            for r in pending:
                if time.monotonic() - last.get(r, 0) > 0.3:
                    last[r] = time.monotonic()
                    try:
                        web.request(self.port, self.url(r), 'chrome')
                    except OSError:
                        pass
            if pending:
                time.sleep(0.05)
        # The bundled converters write the record after the files and hold their slot until then: a step right
        # after settle must not meet a variant whose record is still missing (the files alone would decide).
        web.poll(lambda: not self.converting(), max(1.0, end - time.monotonic()))
        return [r for r in pending if not self.current(r)]

    def converting(self):
        """A converter holds a slot (<state_dir>/slots): it has not written everything yet."""
        try:
            return any(not n.startswith('.') for n in os.listdir(os.path.join(self.state_dir, 'slots')))
        except OSError:
            return False

    proxy = False

    def refused(self, rels, event, exit_code, timeout):
        """Requests rels and waits until event is logged. Returns an error or None."""
        for r in rels:
            try:
                web.request(self.port, self.url(r), 'chrome')
            except OSError:
                pass
        if event and not web.poll(lambda: event in self.site.read_logs(), timeout):
            return 'no %s in the logs' % event
        return None

    def kill_holder(self):
        """Leaves worker.lock behind a process killed with SIGKILL: an imagenext-watch on this site."""
        cfg = os.path.join(self.site.dir, 'holder.toml')
        s = {'root': self.root, 'cache_dir': self.rules_cache(), 'state_dir': self.state_dir, 'inventory': '@daily'}
        with open(cfg, 'w') as f:
            f.write(to_toml(s))
        if plat.IS_ROOT:
            web.run([self.bin('imagenext-watch'), 'prepare', '--config', cfg], self.site.log('holder.log'))
        p = web.Proc([self.bin('imagenext-watch'), '--config', cfg], self.site.log('holder.log'), user=self.user)
        lock = os.path.join(self.state_dir, 'worker.lock')
        if not web.poll(lambda: lock_written(lock), 30):
            p.stop()
            return 'the holder did not take worker.lock'
        p.kill()
        if not os.path.exists(lock):
            return 'worker.lock disappeared with the holder'
        return None

    def restart(self):
        self.stop()
        return self.start()

    def rules_cache(self):
        return self.cache_dir

    def start(self):
        raise NotImplementedError

    def stop(self):
        pass

    def reconfigure(self, settings):
        """New settings; returns None or an error string when the form refuses to start."""
        self.stop()
        self.settings = dict(settings)
        return self.start()


# --- batch and watch: web server rules ---------------------------------------------------------------------------------

def lock_written(path):
    """worker.lock is created first and written after: a holder killed in between leaves a lock without a PID,
    which waits for the 5-minute staleness (by design), not for this scenario's dead-PID takeover."""
    try:
        with open(path) as f:
            return 'pid' in f.read()
    except OSError:
        return False


class RulesForm(Form):
    rules = True
    cache_headers = False
    tool = 'imagenext-batch'

    def __init__(self, ctx, site, settings, records, server):
        super().__init__(ctx, site, settings, records)
        self.server_kind = server
        self.name = '%s-%s' % (self.family, server)
        self.cache_dir = os.path.join(self.root, 'imagenext')
        self.cfg = os.path.join(site.dir, self.family + '.toml')
        self.web = None

    @property
    def tags(self):
        t = super().tags + [self.server_kind]  # nginx, apache, iis: the web server that applies the rules
        if self.server_kind == 'iis' and os.environ.get('INX_IT_IIS_FREQUENT') == 'default':
            t.append('iis-hitcache')  # IIS's default caches lookups of frequently requested files (guide/serve-iis)
        return t

    def write_config(self):
        s = {'root': self.root, 'cache_dir': self.cache_dir, 'state_dir': self.state_dir}
        s.update(self.extra())
        s.update(self.full_settings())
        with open(self.cfg, 'w') as f:
            f.write(to_toml(s))

    def extra(self):
        return {}

    def gen(self, target):
        code, out = web.run([self.bin(self.tool), 'gen', target, '--config', self.cfg], self.site.log('gen.log'))
        if code != 0:
            raise RuntimeError('gen %s failed: %s' % (target, out))
        return out

    def start(self):
        self.write_config()
        if self.server_kind == 'nginx':
            body = ''.join('    location ^~ /%s/ { deny all; }\n' % p for p in self.site.protect)
            body += self.gen('nginx')
            self.web = web.NginxServer(self.site, self.port, body)
        elif self.server_kind == 'apache':
            with open(os.path.join(self.root, '.htaccess'), 'w') as f:
                f.write(self.gen('htaccess'))
            vhost = ''.join('<Directory "%s/%s">\n  Require all denied\n</Directory>\n' % (self.root, p)
                            for p in self.site.protect)
            self.web = web.ApacheServer(self.site, self.port, vhost, allow_override='All')
        elif self.server_kind == 'iis':
            from . import iis
            self.web = iis.IisSite(self.site, self.port, self.gen('iis'))
        self.web.start()
        return None

    def stop(self):
        if self.web:
            self.web.stop()
            self.web = None


class BatchForm(RulesForm):
    family = 'batch'
    worker_lock = True

    def run(self, extra=()):
        return web.run([self.bin('imagenext-batch'), 'run', '--config', self.cfg] + list(extra), self.site.log('batch.log'))

    def settle(self, rels, timeout):
        code, out = self.run()
        if code != 0:
            raise RuntimeError('imagenext-batch run exited %d:\n%s' % (code, out))
        return [r for r in rels if os.path.exists(self.original_path(r)) and not self.current(r)] + \
               [r for r in rels if not os.path.exists(self.original_path(r)) and not self.gone(r)]

    def refused(self, rels, event, exit_code, timeout):
        code, out = self.run()
        if exit_code is not None and code != exit_code:
            return 'imagenext-batch run exited %d, expected %d' % (code, exit_code)
        if event and event not in out:
            return 'no %s in the output of run' % event
        return None

    def reconfigure(self, settings):
        """The documented procedure after changing settings: reset, run, regenerate the rules."""
        self.stop()
        old = self.settings
        self.settings = dict(settings)
        self.write_config()
        if any(old.get(k) != settings.get(k) for k in ('policy', 'min_saving', 'extensions', 'icc', 'webp', 'avif')):
            web.run([self.bin('imagenext-batch'), 'reset', '--yes', '--config', self.cfg], self.site.log('batch.log'))
        return self.start()


class WatchForm(RulesForm):
    family = 'watch'
    tool = 'imagenext-watch'
    worker_lock = True

    def __init__(self, *a):
        super().__init__(*a)
        self.proc = None

    def extra(self):
        return {'inventory': '@daily', 'settle': '1s'}

    def watcher(self):
        if self.proc and self.proc.alive():
            return self.proc
        if plat.IS_ROOT:
            web.run([self.bin('imagenext-watch'), 'prepare', '--config', self.cfg], self.site.log('watch.log'))
        self.proc = web.Proc([self.bin('imagenext-watch'), '--config', self.cfg], self.site.log('watch.log'),
                             user=self.user)
        return self.proc

    def settle(self, rels, timeout):
        p = self.watcher()

        def done():
            if not p.alive():
                return True
            return all(self.current(r) if os.path.exists(self.original_path(r)) else self.gone(r) for r in rels)
        web.poll(done, timeout)
        if not p.alive():
            raise RuntimeError('imagenext-watch exited %s' % p.p.returncode)
        return [r for r in rels if not (self.current(r) if os.path.exists(self.original_path(r)) else self.gone(r))]

    def refused(self, rels, event, exit_code, timeout):
        p = self.watcher()
        if exit_code is not None:
            web.poll(lambda: not p.alive(), timeout)
            if p.alive():
                return 'imagenext-watch kept running, expected exit %d' % exit_code
            if p.p.returncode != exit_code:
                return 'imagenext-watch exited %s, expected %d' % (p.p.returncode, exit_code)
        if event and not web.poll(lambda: event in self.site.read_logs(), timeout):
            return 'no %s in the logs' % event
        return None

    def kill_holder(self):
        """The holder is the watcher itself: kill -9 it; the next settle starts a new one."""
        p = self.watcher()
        lock = os.path.join(self.state_dir, 'worker.lock')
        if not web.poll(lambda: lock_written(lock), 30):
            return 'imagenext-watch did not take worker.lock'
        p.kill()
        return None

    def restart(self):
        self.stop_watcher()
        return super().restart()

    def stop_watcher(self):
        if self.proc:
            self.proc.stop()
            self.proc = None

    def reconfigure(self, settings):
        self.stop_watcher()
        return super().reconfigure(settings)

    def stop(self):
        self.stop_watcher()
        super().stop()


# --- imagenext-server --------------------------------------------------------------------------------------------------

class ServerForm(Form):
    family = 'server'

    def __init__(self, ctx, site, settings, records, mode):
        super().__init__(ctx, site, settings, records)
        self.mode = mode
        self.name = 'server-' + mode
        self.proxy = mode == 'proxy'
        self.cfg = os.path.join(site.dir, 'server.toml')
        self.proc = None
        self.origin = None
        if self.proxy:
            self.root = os.path.join(site.dir, 'copies')

    @property
    def tags(self):
        return super().tags + ['proxy' if self.proxy else 'local']

    def start(self):
        s = {'listen': '127.0.0.1:%d' % self.port, 'root': self.root, 'cache_dir': self.cache_dir,
             'state_dir': self.state_dir}
        if self.proxy:
            if self.origin is None:
                self.origin = web.Origin(self.site.root, self.site.protect)
            s.update(origin='http://127.0.0.1:%d' % self.origin.port, revalidate='0s', error_cache='0s')
        s.update(self.full_settings())
        with open(self.cfg, 'w') as f:
            f.write(to_toml(s))
        if plat.IS_ROOT:
            code, out = web.run([self.bin('imagenext-server'), 'prepare', '--config', self.cfg], self.site.log('server.log'))
            if code != 0:
                self.down = True
                return 'prepare exited %d' % code
        self.proc = web.Proc([self.bin('imagenext-server'), '--config', self.cfg], self.site.log('server.log'),
                             user=self.user)
        if not web.wait_port(self.port, self.proc.p):
            self.down = True
            return 'imagenext-server exited %s' % self.proc.p.poll()
        self.down = False
        return None

    def refused(self, rels, event, exit_code, timeout):
        if self.down:
            if exit_code is not None and self.proc and self.proc.p.returncode != exit_code:
                return 'imagenext-server exited %s, expected %d' % (self.proc.p.returncode, exit_code)
            if event and event not in self.site.read_logs():
                return 'no %s in the logs' % event
            return None
        return super().refused(rels, event, None, timeout)

    def stop(self):
        if self.proc:
            self.proc.stop()
            self.proc = None

    def close(self):
        self.stop()
        if self.origin:
            self.origin.stop()


# --- the Apache and nginx modules --------------------------------------------------------------------------------------

class ApacheModule(Form):
    family = 'apache-module'
    name = 'apache-module'

    def start(self):
        mod = self.ctx.apache_module
        s = {'cache_dir': self.cache_dir, 'state_dir': self.state_dir}
        s.update(self.full_settings())
        vhost = 'LoadModule imagenext_module %s\nImageNext On\n%s\n' % (mod, to_apache(s))
        vhost += ''.join('<Directory "%s/%s">\n  Require all denied\n</Directory>\n' % (self.root, p)
                         for p in self.site.protect)
        self.web = web.ApacheServer(self.site, self.port, vhost)
        self.web.start()
        return None

    def stop(self):
        if getattr(self, 'web', None):
            self.web.stop()
            self.web = None


class NginxModule(Form):
    family = 'nginx-module'
    name = 'nginx-module'

    def start(self):
        s = {'cache_dir': self.cache_dir, 'state_dir': self.state_dir}
        s.update(self.full_settings())
        body = '    imagenext {\n      %s\n    }\n' % to_nginx(s)
        body += ''.join('    location ^~ /%s/ { deny all; }\n' % p for p in self.site.protect)
        self.web = web.NginxServer(self.site, self.port, body, module=self.ctx.nginx_module)
        self.web.start()
        return None

    def stop(self):
        if getattr(self, 'web', None):
            self.web.stop()
            self.web = None


# --- PHP -------------------------------------------------------------------------------------------------------------

class PhpForm(Form):
    family = 'php'

    def __init__(self, ctx, site, settings, records, sapi):
        super().__init__(ctx, site, settings, records)
        self.sapi = sapi
        self.name = 'php-' + sapi
        self.app = os.path.join(self.root, 'imagenext')
        self.cache_dir = os.path.join(self.app, 'cache')
        self.state_dir = os.path.join(self.app, '.state')
        self.fpm = None
        self.installed = False

    def current(self, rel):
        """Also the settings checked: until then imagenext.php answers with the original (unchecked settings)."""
        if not super().current(rel):
            return False
        try:
            return int(os.stat(os.path.join(self.state_dir, 'settings')).st_mtime) >= \
                int(os.stat(os.path.join(self.state_dir, 'effective.toml')).st_mtime)
        except OSError:
            return False

    def install(self):
        # imagenext/ as the zip has it (php/build.sh): imagenext.php, config.php, .htaccess, the binary
        shutil.copytree(os.path.join(self.ctx.repo, 'php', 'imagenext'), self.app, dirs_exist_ok=True)
        self.site.extra_logs.append(os.path.join(self.state_dir, 'log', 'imagenext.log'))
        b = os.path.join(self.app, 'bin', '%s-%s' % (plat.OS, plat.ARCH))
        os.makedirs(b, exist_ok=True)
        shutil.copy(self.bin('imagenext-batch'), b)
        os.chmod(os.path.join(b, 'imagenext-batch'), 0o644)  # as an FTP upload leaves it; imagenext.php restores +x
        # the admin token, as `imagenext-batch gen admin-token` suggests it (?setup is not used here)
        code, out = web.run([self.bin('imagenext-batch'), 'gen', 'admin-token'], self.site.log('php-cli.log'))
        self.token_line = next(line.split(':', 1)[1].strip() for line in out.splitlines()
                               if line.startswith('config.php:'))
        self.installed = True

    def write_config(self):
        # PHP compares times in whole seconds and rewrites effective.toml while config.php is not older than it, so
        # an upload must come at least a second after the last effective.toml (as an upload "a moment later"), and
        # config.php gets a time a second in the past (requests in the second of an upload see unchecked settings)
        eff = os.path.join(self.state_dir, 'effective.toml')
        if os.path.exists(eff):
            web.poll(lambda: int(time.time()) >= int(os.stat(eff).st_mtime) + 2, 4)
        cfg = os.path.join(self.app, 'config.php')
        with open(cfg, 'w') as f:
            f.write(to_php(self.full_settings(), self.token_line))
        t = int(time.time()) - 1
        os.utime(cfg, (t, t))
        php = plat.php_cli()
        code, out = web.run([php, '-r', 'define("INX_TEST", 1); require $argv[1]; $s = inx_settings($argv[2]);'
                             ' if (!$s["ok"]) { fwrite(STDERR, implode("\\n", $s["errors"])); exit(2); }'
                             ' echo inx_htaccess_block($s, "/imagenext/imagenext.php");',
                             os.path.join(self.app, 'imagenext.php'), self.app], self.site.log('php-cli.log'))
        if code != 0:
            raise RuntimeError('config.php: ' + out)
        with open(os.path.join(self.root, '.htaccess'), 'w') as f:
            f.write(out)
        self.site.chown_tree(self.app, self.user)

    def start(self):
        if not self.installed:
            self.install()
            self.write_config()
        protect = ''.join('<Directory "%s/%s">\n  Require all denied\n</Directory>\n' % (self.root, p)
                          for p in self.site.protect)
        if self.sapi == 'fpm':
            fport = plat.free_port()
            d = os.path.join(self.site.dir, 'fpm')
            os.makedirs(d, exist_ok=True)
            conf = os.path.join(d, 'php-fpm.conf')
            u = ('user = %s\ngroup = %s\n' % (self.user, self.user)) if self.user else ''
            with open(conf, 'w') as f:
                f.write('[global]\npid = %s/fpm.pid\nerror_log = %s/php-fpm.log\ndaemonize = no\n'
                        '[www]\n%slisten = 127.0.0.1:%d\npm = static\npm.max_children = 4\n'
                        'catch_workers_output = yes\nclear_env = no\n' % (d, self.site.logs, u, fport))
            self.fpm = web.Proc([plat.php_fpm(), '-F', '-y', conf] + (['-R'] if plat.IS_ROOT else []),
                                self.site.log('php-fpm.out'))
            if not web.wait_port(fport, self.fpm.p):
                raise RuntimeError('php-fpm did not start:\n' + self.site.read_logs())
            vhost = '<FilesMatch "\\.php$">\n  SetHandler "proxy:fcgi://127.0.0.1:%d"\n</FilesMatch>\n' % fport
            self.web = web.ApacheServer(self.site, self.port, vhost + protect, modules=['proxy', 'proxy_fcgi'],
                                        allow_override='All')
        else:
            name, path = plat.Apache().php_module()
            vhost = 'LoadModule %s %s\n<FilesMatch "\\.php$">\n  SetHandler application/x-httpd-php\n</FilesMatch>\n' % (
                name, path)
            self.web = web.ApacheServer(self.site, self.port, vhost + protect, mpm='prefork', allow_override='All')
        self.web.start()
        return None

    def stop(self):
        if getattr(self, 'web', None):
            self.web.stop()
            self.web = None
        if self.fpm:
            self.fpm.stop()
            self.fpm = None

    def reconfigure(self, settings):
        """config.php edited and uploaded again; the web server keeps running."""
        self.settings = dict(settings)
        self.write_config()
        return None


# --- the catalogue of forms --------------------------------------------------------------------------------------------

def make(name, ctx, site, settings, records):
    if name in ('batch-nginx', 'batch-apache', 'batch-iis'):
        return BatchForm(ctx, site, settings, records, name.split('-')[1])
    if name in ('watch-nginx', 'watch-apache', 'watch-iis'):
        return WatchForm(ctx, site, settings, records, name.split('-')[1])
    if name in ('server-local', 'server-proxy'):
        return ServerForm(ctx, site, settings, records, name.split('-')[1])
    if name == 'apache-module':
        return ApacheModule(ctx, site, settings, records)
    if name == 'nginx-module':
        return NginxModule(ctx, site, settings, records)
    if name in ('php-fpm', 'php-mod'):
        return PhpForm(ctx, site, settings, records, name.split('-')[1])
    raise ValueError('unknown form ' + name)


ALL = ['batch-nginx', 'batch-apache', 'batch-iis', 'watch-nginx', 'watch-apache', 'watch-iis', 'server-local',
       'server-proxy', 'apache-module', 'nginx-module', 'php-fpm', 'php-mod']


def available(ctx):
    """The forms this machine can run, and why the others are left out."""
    n, a = plat.Nginx(), plat.Apache()
    have, why = [], {}
    for f in ALL:
        reason = None
        if f.endswith('-nginx') and not n.bin:
            reason = 'no nginx'
        elif f.endswith('-apache') and not (a.bin and a.modules_dir):
            reason = 'no Apache'
        elif f.endswith('-iis') and not plat.IS_WINDOWS:
            reason = 'IIS is Windows only'
        elif f.endswith('-iis'):
            from . import iis
            reason = iis.unavailable()
        elif f == 'apache-module' and not ctx.apache_module:
            reason = 'module not built (INX_APACHE_MODULE)'
        elif f == 'nginx-module' and not ctx.nginx_module:
            reason = 'module not built (INX_NGINX_MODULE)'
        elif f.startswith('php-') and not plat.php_cli():
            reason = 'no php'
        elif f == 'php-fpm' and not (plat.php_fpm() and a.bin):
            reason = 'no php-fpm'
        elif f == 'php-mod' and not (a.bin and a.php_module()):
            reason = 'no mod_php'
        if reason:
            why[f] = reason
        else:
            have.append(f)
    return have, why
