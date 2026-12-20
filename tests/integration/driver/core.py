"""Reads the scenarios, runs them against the forms (with records auto / off / broken), checks the responses and
compares the three runs of each scenario."""

import argparse
import concurrent.futures
import fnmatch
import glob
import json
import os
import re
import shutil
import sys
import threading
import time
import traceback

try:
    import tomllib
except ImportError:  # Python < 3.11
    sys.exit('the integration driver needs Python 3.11 or later (tomllib)')

from . import forms, plat, web

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = os.path.dirname(os.path.dirname(HERE))
FIXTURES = os.path.join(HERE, 'fixtures')
SCENARIOS = os.path.join(HERE, 'scenarios')

MIME = {'jpg': 'image/jpeg', 'jpeg': 'image/jpeg', 'png': 'image/png', 'gif': 'image/gif', 'txt': 'text/plain',
        'webp': 'image/webp', 'avif': 'image/avif'}
CACHE = {'short': 'public, max-age=5', 'long': 'public, max-age=86400'}
# min_size = "0": some fixtures are a few bytes (huge.png, corrupt.jpg) and test other refusals
DEFAULTS = {'short_cache': '5s', 'long_cache': '1d', 'min_free': '0', 'min_size': '0'}
SETTLE_TIMEOUT = float(os.environ.get('INX_IT_TIMEOUT', '90'))


class Fail(Exception):
    pass


class Ctx:
    def __init__(self, bins, work, apache_module, nginx_module):
        self.bins, self.work, self.repo = bins, work, REPO
        self.apache_module, self.nginx_module = apache_module, nginx_module


class Site:
    """A temporary site: <dir>/root (the document root), logs/, and whatever the form adds."""

    def __init__(self, path, protect):
        self.dir = path
        shutil.rmtree(path, ignore_errors=True)
        self.root = os.path.join(path, 'root')
        self.logs = os.path.join(path, 'logs')
        self.outside = os.path.join(path, 'outside')
        for d in (self.root, self.logs, self.outside):
            os.makedirs(d)
        self.protect = list(protect)
        self.user = plat.web_user()
        if plat.IS_ROOT:
            # the web servers' children run as the web user: they must reach the site and write their logs
            for d in (path, self.root, self.outside):
                os.chmod(d, 0o755)
            self.chown_tree(self.logs, self.user)
        self.extra_logs = []

    def log(self, name):
        return os.path.join(self.logs, name)

    def read_logs(self):
        out = []
        for p in sorted(glob.glob(os.path.join(self.logs, '*'))) + self.extra_logs:
            try:
                with open(p, encoding='utf-8', errors='replace') as f:
                    out.append('--- %s\n%s' % (os.path.basename(p), f.read()))
            except OSError:
                pass
        return '\n'.join(out)

    def chown_tree(self, path, user):
        if not (plat.IS_ROOT and user):
            return
        import pwd
        pw = pwd.getpwnam(user)
        for dp, dn, fn in os.walk(path):
            os.chown(dp, pw.pw_uid, pw.pw_gid)
            for n in fn:
                os.chown(os.path.join(dp, n), pw.pw_uid, pw.pw_gid)

    def put(self, base, rel, fixture, mtime=None):
        dst = os.path.join(base, *rel.split('/'))
        old = os.stat(dst).st_mtime_ns if os.path.exists(dst) else None
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        tmp = dst + '.part'
        shutil.copyfile(os.path.join(FIXTURES, fixture), tmp)
        os.replace(tmp, dst)
        if plat.IS_ROOT:
            for d in (os.path.dirname(dst),):
                os.chmod(d, 0o755)
        if mtime is not None:
            if isinstance(mtime, str) and mtime == 'same':
                t = old
            elif isinstance(mtime, str) and mtime[0] in '+-':
                t = (old if old is not None else time.time_ns()) + int(float(mtime) * 1e9)
            else:
                t = int(float(mtime) * 1e9)
            os.utime(dst, ns=(t, t))


def load_scenarios(pattern='*'):
    out = []
    for p in sorted(glob.glob(os.path.join(SCENARIOS, '*.toml'))):
        with open(p, 'rb') as f:
            doc = tomllib.load(f)
        items = doc.get('scenario', [doc])
        for s in items:
            s['_file'] = os.path.basename(p)
            if any(fnmatch.fnmatch(s['id'], p) for p in pattern.split(',')):
                out.append(s)
    ids = [s['id'] for s in out]
    dup = {i for i in ids if ids.count(i) > 1}
    if dup:
        sys.exit('duplicate scenario ids: %s' % ', '.join(sorted(dup)))
    return out


def applies(scn, form):
    """None if the scenario runs on the form, else why not."""
    tags = set(form.tags)
    for t in scn.get('only', []):
        if t not in tags:
            return 'only for %s' % ', '.join(scn['only'])
    for t, why in scn.get('skip', {}).items():
        if t in tags:
            return why
    return None


def merged(step, key, tags):
    e = dict(step.get(key, {}))
    for t in tags:
        e.update(step.get('on', {}).get(t, {}))
    return e


def kind_of(resp, form, rel, variant_bytes):
    ct = (resp.h('content-type') or '').split(';')[0].strip()
    if ct in ('image/webp', 'image/avif'):
        return ct.split('/')[1]
    return 'original' if ct.startswith('image/') else ct or 'none'


class Runner:
    def __init__(self, ctx, scn, form_name, records):
        self.ctx, self.scn, self.form_name, self.records = ctx, scn, form_name, records
        self.site = Site(os.path.join(ctx.work, form_name, records, scn['id']), scn.get('protect', []))
        self.settings = dict(DEFAULTS)
        self.settings.update(scn.get('settings', {}))
        self.form = forms.make(form_name, ctx, self.site, self.settings, records)
        self.transcript = []
        self.vars = {}
        self.checks = 0

    # where originals are written: the document root, or the origin's in proxy mode
    @property
    def originals(self):
        return self.site.root

    def run(self):
        f = self.form
        for item in self.scn.get('site', []):
            self.site.put(self.site.root if not item.get('outside') else self.site.outside, item['path'],
                          item['fixture'], item.get('mtime'))
        if self.records == 'broken':
            f.break_records()
        err = f.start()
        if err:
            raise Fail('start: ' + err)
        try:
            for i, step in enumerate(self.scn.get('step', [])):
                self.step(i + 1, step)
        finally:
            f.stop()
            if hasattr(f, 'close'):
                f.close()

    def step(self, n, step):
        tags = self.form.tags
        where = 'step %d' % n
        if 'request' in step:
            self.do_request(where, step, tags)
        elif 'settle' in step:
            rels = step['settle']
            o = merged(step, 'expect', tags)
            if o.get('skip'):
                return
            left = self.form.settle(rels, SETTLE_TIMEOUT)
            if left:
                raise Fail('%s: settle: not converted within %ds: %s' % (where, SETTLE_TIMEOUT, ', '.join(left)))
        elif 'refused' in step:
            r = step['refused']
            o = merged(step, 'expect', tags)
            if o.get('skip'):
                return
            before = self.form.cache_snapshot()
            err = self.form.refused(r.get('paths', []), o.get('log', r.get('log')), o.get('exit', r.get('exit')),
                                    SETTLE_TIMEOUT)
            if err:
                raise Fail('%s: refused: %s' % (where, err))
            after = self.form.cache_snapshot()
            changed = sorted(set(k for k in set(before) | set(after) if before.get(k) != after.get(k)))
            if changed and not o.get('allow_changes'):
                raise Fail('%s: refused: the cache changed: %s' % (where, ', '.join(changed[:5])))
        elif 'put' in step:
            p = step['put']
            self.site.put(self.originals, p['path'], p['fixture'], p.get('mtime'))
        elif 'delete' in step:
            os.remove(os.path.join(self.originals, *step['delete'].split('/')))
        elif 'configure' in step:
            s = dict(self.settings)
            for k, v in step['configure'].items():
                if isinstance(v, str):
                    v = v.replace('{site}', self.site.dir)
                if v == '':
                    s.pop(k, None)
                else:
                    s[k] = v
            self.settings = s
            o = merged(step, 'expect', tags)
            err = self.form.reconfigure(s)
            if o.get('start') == 'fails':
                if not err:
                    raise Fail('%s: configure: expected the form to refuse to start' % where)
            elif err:
                raise Fail('%s: configure: %s' % (where, err))
        elif 'edit_state' in step:
            e = step['edit_state']
            p = os.path.join(self.form.state_dir, e['file'])
            with open(p) as fh:
                t = fh.read()
            t2 = re.sub(e['pattern'], e['replace'], t, flags=re.M)
            if t2 == t:
                raise Fail('%s: edit_state: %s did not match in %s' % (where, e['pattern'], t))
            with open(p, 'w') as fh:
                fh.write(t2)
        elif 'files' in step:
            o = merged(step, 'files', tags)
            for spec in o.get('present', []):
                if not os.path.exists(self.path(spec)):
                    raise Fail('%s: missing %s' % (where, spec))
                self.checks += 1
            for spec in o.get('absent', []):
                if os.path.exists(self.path(spec)):
                    raise Fail('%s: unexpected %s' % (where, spec))
                self.checks += 1
            for pat in o.get('no_temp', []):
                left = [os.path.join(dp, x) for dp, dn, fn in os.walk(self.path(pat)) for x in fn
                        if x.endswith('.tmp') or x.endswith('.part')]
                if left:
                    raise Fail('%s: temporary files left: %s' % (where, ', '.join(left[:5])))
        elif 'wait_log' in step:
            o = merged(step, 'expect', tags)
            if o.get('skip'):
                return
            ev = step['wait_log']
            if not web.poll(lambda: ev in self.site.read_logs(), SETTLE_TIMEOUT):
                raise Fail('%s: no %s in the logs' % (where, ev))
        elif 'restart' in step:
            o = merged(step, 'expect', tags)
            err = self.form.restart()
            if o.get('start') == 'fails':
                if not err:
                    raise Fail('%s: restart: expected the form to refuse to start' % where)
            elif err:
                raise Fail('%s: restart: %s' % (where, err))
        elif 'kill_holder' in step:
            err = self.form.kill_holder()
            if err:
                raise Fail('%s: kill_holder: %s' % (where, err))
        elif 'concurrent' in step:
            self.do_concurrent(where, step['concurrent'])
        else:
            raise Fail('%s: unknown step %s' % (where, list(step)))

    def path(self, spec):
        base, _, rel = spec.partition(':')
        d = {'cache': self.form.cache_dir, 'root': self.site.root, 'state': self.form.state_dir,
             'site': self.site.dir, 'copies': self.form.root}[base]
        return os.path.join(d, *rel.split('/'))

    def do_request(self, where, step, tags):
        rq = dict(step['request'])
        e = merged(step, 'expect', tags)
        if e.get('skip'):
            return
        path = rq.get('path') or self.form.url(rq['file'])
        rel = rq.get('file') or self.rel_of(path)
        headers = {}
        for k, v in rq.get('headers', {}).items():
            headers[k] = re.sub(r'\$(\w+)', lambda m: self.vars.get(m.group(1), ''), v)
        method = rq.get('method', 'GET')
        where = '%s %s %s (Accept %s)' % (where, method, path, rq.get('accept', 'chrome'))
        # eventually = <seconds>: the forms may answer from a state up to a second old (settings, records)
        end = time.monotonic() + float(e.pop('eventually', step.get('eventually', 0)))
        while True:
            resp = web.request(self.form.port, path, rq.get('accept', 'chrome'), method, headers)
            problems, kind = self.check(resp, e, rel, method)
            if not problems or time.monotonic() >= end:
                break
            time.sleep(0.1)
        for name, var in rq.get('save', {}).items():
            self.vars[var] = resp.h(name) or ''
        self.checks += 1
        if problems:
            raise Fail('%s: %s\n      headers: %s' % (where, '; '.join(problems), {k: v for k, v in resp.headers.items()}))
        if not step.get('records_dependent'):
            self.transcript.append((where, resp.status, kind, 'accept' in (resp.h('vary') or '').lower(),
                                    resp.h('cache-control')))

    def check(self, resp, e, rel, method):
        problems = []
        got_kind = kind_of(resp, self.form, rel, None)
        status_in = e.get('status_in')
        typ = e.get('type')
        status = e.get('status', 200 if typ in ('original', 'webp', 'avif') and not status_in else None)
        if status is not None and resp.status != status:
            problems.append('status %d, expected %d' % (resp.status, status))
        if status_in and resp.status not in status_in:
            problems.append('status %d, expected one of %s' % (resp.status, status_in))
        if typ:
            want = MIME.get(typ) if typ in ('webp', 'avif') else MIME.get(rel.rsplit('.', 1)[-1].lower())
            ct = (resp.h('content-type') or '').split(';')[0].strip()
            if ct != want:
                problems.append('Content-Type %s, expected %s (%s)' % (ct or 'none', want, typ))
            elif resp.status in (200, 206) and method == 'GET':
                if typ == 'original':
                    src = os.path.join(self.originals, *rel.split('/'))
                else:
                    src = self.form.variant_path(rel, typ)
                try:
                    with open(src, 'rb') as fh:
                        data = fh.read()
                except OSError:
                    data = None
                if resp.status == 206:
                    m = re.match(r'bytes (\d+)-(\d+)/(\d+)', resp.h('content-range') or '')
                    if not m or data is None or data[int(m.group(1)):int(m.group(2)) + 1] != resp.body:
                        problems.append('the 206 body is not the range of %s' % src)
                elif data is None or resp.body != data:
                    problems.append('the body is not %s (%d bytes, file %s bytes)' % (
                        src, len(resp.body), 'missing' if data is None else len(data)))
        if 'vary' in e:
            want = e['vary']
            if self.form.rules and want is False and typ == 'original' and rel.rsplit('.', 1)[-1].lower() in \
                    ('jpg', 'jpeg', 'png', 'gif'):
                want = True  # the rules send Vary: Accept with every image
            has = 'accept' in (resp.h('vary') or '').lower()
            if has != want:
                problems.append('Vary: %s, expected %s' % (resp.h('vary'), 'Accept' if want else 'none'))
        if 'cache' in e:
            want = e['cache'] if self.form.cache_headers else 'none'
            got = resp.h('cache-control')
            if want == 'none' and got:
                problems.append('Cache-Control: %s, expected none' % got)
            elif want != 'none' and got != CACHE[want]:
                problems.append('Cache-Control: %s, expected %s (%s)' % (got, CACHE[want], want))
        for h, v in e.get('headers', {}).items():
            got = resp.h(h)
            if (v is None and got is not None) or (v is not None and not re.fullmatch(v, got or '')):
                problems.append('%s: %s, expected %s' % (h, got, v))
        if 'body_contains' in e and e['body_contains'].encode() not in resp.body:
            problems.append('the body does not contain %r' % e['body_contains'])
        if 'body_len' in e and len(resp.body) != e['body_len']:
            problems.append('body of %d bytes, expected %d' % (len(resp.body), e['body_len']))
        if 'not_body' in e:
            other = self.path(e['not_body'])
            with open(other, 'rb') as fh:
                if resp.body and resp.body == fh.read():
                    problems.append('the body is %s, which must not be reachable' % e['not_body'])
        return problems, got_kind

    def rel_of(self, path):
        from urllib.parse import unquote
        return unquote(path.split('?')[0]).lstrip('/')

    def do_concurrent(self, where, c):
        paths = [self.form.url(p) for p in c['files']] * c.get('repeat', 4)

        def one(p):
            return p, web.request(self.form.port, p, c.get('accept', 'chrome'))
        with concurrent.futures.ThreadPoolExecutor(len(paths)) as ex:
            results = list(ex.map(one, paths))
        for p, r in results:
            rel = self.rel_of(p)
            if r.status != 200:
                raise Fail('%s: %s got %d' % (where, p, r.status))
            cl = r.h('content-length')
            if cl is not None and int(cl) != len(r.body):
                raise Fail('%s: %s Content-Length %s but %d bytes' % (where, p, cl, len(r.body)))
            with open(os.path.join(self.originals, *rel.split('/')), 'rb') as fh:
                orig = fh.read()
            if r.body == orig:
                continue
            b = r.body
            if b[:4] == b'RIFF' and b[8:12] == b'WEBP' and int.from_bytes(b[4:8], 'little') == len(b) - 8:
                continue
            if b[4:12] in (b'ftypavif', b'ftypavis'):
                continue
            raise Fail('%s: %s: a body that is neither the original nor a whole variant (%d bytes)' % (
                where, p, len(b)))
        self.checks += len(results)


def run_one(ctx, scn, form, records):
    r = Runner(ctx, scn, form, records)
    t = time.monotonic()
    try:
        r.run()
        return {'ok': True, 'ms': int((time.monotonic() - t) * 1000), 'transcript': r.transcript, 'checks': r.checks}
    except Fail as e:
        return {'ok': False, 'ms': int((time.monotonic() - t) * 1000), 'error': str(e),
                'logs': tail(r.site.read_logs())}
    except Exception as e:
        return {'ok': False, 'ms': int((time.monotonic() - t) * 1000),
                'error': '%s: %s\n%s' % (type(e).__name__, e, traceback.format_exc()), 'logs': tail(r.site.read_logs())}


def tail(s, n=60):
    lines = s.splitlines()
    return '\n'.join(lines[-n:])


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):  # Windows consoles default to cp1252; logs hold any character
        stream.reconfigure(encoding='utf-8', errors='replace')
    ap = argparse.ArgumentParser(prog='tests/integration/run.py', description=__doc__)
    ap.add_argument('--bins', default=os.environ.get('INX_BINS'), help='directory with the imagenext-* programs')
    ap.add_argument('--forms', default='auto', help='comma-separated forms, or auto (every form this machine has)')
    ap.add_argument('--records', default='auto,off,broken')
    ap.add_argument('--scenario', default='*', help='glob of scenario ids')
    ap.add_argument('--jobs', type=int, default=int(os.environ.get('INX_IT_JOBS') or 0) or min(8, os.cpu_count() or 2))
    ap.add_argument('--work', default=os.environ.get('INX_IT_WORK') or os.path.join(REPO, 'target', 'it-work'))
    ap.add_argument('--apache-module', default=os.environ.get('INX_APACHE_MODULE'))
    ap.add_argument('--nginx-module', default=os.environ.get('INX_NGINX_MODULE'))
    ap.add_argument('--list', action='store_true', help='list scenarios and forms, run nothing')
    ap.add_argument('--json', help='write the results here')
    a = ap.parse_args(argv)

    scns = load_scenarios(a.scenario)
    ctx = Ctx(os.path.abspath(a.bins) if a.bins else None, os.path.abspath(a.work), a.apache_module, a.nginx_module)
    have, why = forms.available(ctx)
    chosen = have if a.forms == 'auto' else [f for f in a.forms.split(',') if f]
    for f in chosen:
        if f not in have:
            sys.exit('form %s is not available here: %s' % (f, why.get(f, 'unknown form')))
    modes = a.records.split(',')
    print('platform: %s' % json.dumps(plat.describe()))
    print('forms: %s' % ', '.join(chosen))
    for f, w in why.items():
        print('  not here: %s (%s)' % (f, w))
    print('scenarios: %d, records: %s' % (len(scns), ', '.join(modes)))
    if a.list:
        for s in scns:
            print('  %-28s %s' % (s['id'], s.get('title', '')))
        return 0
    if not ctx.bins:
        sys.exit('--bins (or INX_BINS) is required')
    os.makedirs(ctx.work, exist_ok=True)
    if plat.IS_ROOT:
        os.chmod(ctx.work, 0o755)

    tasks = []
    skipped = []
    for f in chosen:
        probe = forms.make(f, ctx, _Dummy(), {}, 'auto')
        for s in scns:
            for m in modes:
                probe.records = m
                w = applies(s, probe)
                if w:
                    if m == modes[0]:
                        skipped.append((f, s['id'], w))
                    continue
                tasks.append((f, s, m))
        if hasattr(probe, 'close'):
            probe.close()
    lock = threading.Lock()
    results = {}
    t0 = time.monotonic()

    def go(task):
        f, s, m = task
        res = run_one(ctx, s, f, m)
        with lock:
            results[(f, s['id'], m)] = res
            mark = 'ok  ' if res['ok'] else 'FAIL'
            print('%s %-14s %-7s %-28s %5.1fs' % (mark, f, m, s['id'], res['ms'] / 1000), flush=True)
            if not res['ok']:
                print('     ' + res['error'].replace('\n', '\n     '))
        return res

    with concurrent.futures.ThreadPoolExecutor(a.jobs) as ex:
        list(ex.map(go, tasks))

    # records off / broken must answer as records auto did
    diffs = []
    for (f, sid, m), res in sorted(results.items()):
        if m == 'auto' or not res['ok']:
            continue
        base = results.get((f, sid, 'auto'))
        if not base or not base['ok']:
            continue
        a_t, b_t = base['transcript'], res['transcript']
        for x, y in zip(a_t, b_t):
            if x[1:] != y[1:]:
                diffs.append((f, sid, m, '%s: auto %s, %s %s' % (x[0], x[1:], m, y[1:])))
                break
        else:
            if len(a_t) != len(b_t):
                diffs.append((f, sid, m, 'different number of responses'))
    for d in diffs:
        print('DIFF %-14s %-7s %-28s %s' % (d[0], d[2], d[1], d[3]))

    failed = [(k, r) for k, r in sorted(results.items()) if not r['ok']]
    for (f, sid, m), r in failed:
        print('\n==== FAIL %s / %s / records %s\n%s\n---- logs (tail)\n%s' % (f, sid, m, r['error'], r.get('logs', '')))
    checks = sum(r.get('checks', 0) for r in results.values())
    wall = time.monotonic() - t0
    print('\n%d runs (%d forms x %d scenarios x records %s), %d checks, %d failed, %d differences, %d skipped, %.0fs' % (
        len(results), len(chosen), len(scns), '/'.join(modes), checks, len(failed), len(diffs), len(skipped), wall))
    summary = {'platform': plat.describe(), 'forms': chosen, 'not_here': why, 'scenarios': len(scns),
               'runs': len(results), 'checks': checks, 'failed': ['%s/%s/%s' % k for k, _ in failed],
               'differences': ['%s/%s/%s: %s' % (d[0], d[1], d[2], d[3]) for d in diffs],
               'skipped': ['%s/%s: %s' % x for x in skipped], 'seconds': int(wall)}
    if a.json:
        with open(a.json, 'w') as fh:
            json.dump(summary, fh, indent=1)
    gs = os.environ.get('GITHUB_STEP_SUMMARY')
    if gs:
        with open(gs, 'a') as fh:
            fh.write('### Integration: %s %s\n\n' % (plat.OS, plat.ARCH))
            fh.write('%d runs, %d checks, **%d failed**, %d differences, %d skipped, %ds\n\n' % (
                len(results), checks, len(failed), len(diffs), len(skipped), wall))
            fh.write('| Form | Runs | Failed |\n|---|---|---|\n')
            for f in chosen:
                n = [k for k in results if k[0] == f]
                fl = [k for k in n if not results[k]['ok']]
                fh.write('| %s | %d | %s |\n' % (f, len(n), ', '.join('%s/%s' % (k[1], k[2]) for k in fl) or '0'))
            for f, w in why.items():
                fh.write('| %s | - | not here: %s |\n' % (f, w))
            fh.write('\n')
    return 1 if failed or diffs else 0


class _Dummy:
    """A site stand-in for asking a form its tags."""
    dir = root = logs = outside = os.devnull
    protect = []

    def log(self, n):
        return os.devnull
