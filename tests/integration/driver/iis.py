"""IIS sites for the rules forms on Windows (`gen iis` merged into web.config), managed with appcmd."""

import os
import subprocess
import threading

from . import web

APPCMD = os.path.join(os.environ.get('WINDIR', r'C:\Windows'), 'System32', 'inetsrv', 'appcmd.exe')
REWRITE = os.path.join(os.environ.get('WINDIR', r'C:\Windows'), 'System32', 'inetsrv', 'rewrite.dll')
_lock = threading.Lock()  # appcmd edits applicationHost.config: one at a time


def unavailable():
    if not os.path.isfile(APPCMD):
        return 'IIS is not installed'
    if not os.path.isfile(REWRITE):
        return 'IIS URL Rewrite is not installed'
    return None


def appcmd(*args):
    with _lock:
        r = subprocess.run([APPCMD] + list(args), capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr


class IisSite:
    def __init__(self, site, port, rules):
        self.site, self.port = site, port
        self.name = 'inx-%d' % port
        # gen iis prints <rewrite> and <staticContent> for <system.webServer>, after two comment lines
        body = '\n'.join(line for line in rules.splitlines() if not line.startswith('<!--'))
        if site.protect:
            # protected directories: hidden (404), as URL Authorization is an optional IIS feature
            body += '\n<security><requestFiltering><hiddenSegments>%s</hiddenSegments></requestFiltering></security>' % \
                ''.join('<add segment="%s" />' % p for p in site.protect)

        with open(os.path.join(site.root, 'web.config'), 'w', encoding='utf-8') as f:
            f.write('<?xml version="1.0" encoding="UTF-8"?>\n<configuration>\n<system.webServer>\n'
                    '<httpErrors existingResponse="PassThrough" />\n%s\n</system.webServer>\n</configuration>\n' % body)
        self.started = False

    def start(self):
        # An explicit id: appcmd otherwise gives a new site the lowest free id, often one just deleted, and IIS keeps
        # caches and URL mappings by site id for a moment, so the new site served the deleted site's files. Ports are
        # never handed out twice (plat.free_port), so the port makes a unique id.
        code, out = appcmd('add', 'site', '/name:' + self.name, '/id:%d' % self.port,
                           '/bindings:http/127.0.0.1:%d:' % self.port, '/physicalPath:' + self.site.root)
        if code != 0:
            raise RuntimeError('appcmd add site: ' + out)
        self.started = True
        if os.environ.get('INX_IT_IIS_FREQUENT') != 'default':
            # as guide/serve-iis recommends: no "frequently hit" files, so IIS caches no file lookups for the site
            appcmd('set', 'config', self.name, '/section:system.webServer/serverRuntime',
                   '/frequentHitThreshold:2147483647', '/commit:apphost')
        # the application pool's identity (IIS_IUSRS) reads the site
        subprocess.run(['icacls', self.site.dir, '/grant', 'IIS_IUSRS:(OI)(CI)RX', '/T', '/Q'], capture_output=True)
        appcmd('start', 'site', '/site.name:' + self.name)
        if not web.wait_port(self.port, None, 30):
            raise RuntimeError('IIS site %s did not answer on %d' % (self.name, self.port))

    def stop(self):
        if self.started:
            appcmd('stop', 'site', '/site.name:' + self.name)
            appcmd('delete', 'site', '/site.name:' + self.name)
            self.started = False
