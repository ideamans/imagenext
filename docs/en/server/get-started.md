---
title: "Getting started"
description: "Install imagenext-server for a local document root, put it behind nginx or Apache, and verify it."
---

# Getting started

## 1. Install

```sh
sudo apt install imagenext-server    # or: sudo dnf install imagenext-server
```

Add the pkg.imagenext.net repository first ([Installation](../guide/install)). The package installs the
`imagenext-server` service, disabled, which runs as the web server's user (`www-data`; `apache` on RHEL-compatible
systems: [the user that converts](../reference/configuration#service-user)); it does not start the service. FreeBSD's
package (`pkg install imagenext-server`) installs the rc.d script the same way ([FreeBSD](./operations#freebsd)).
On Windows, the install script (`install.ps1`, as in [Installation](../guide/install#windows)) installs the program
only: [register the service](./operations#running-as-a-service) with `imagenext-server service install`, as with an archive. On macOS (`brew install imagenext/tap/imagenext-server`),
which is for testing, run it in the foreground.

## 2. Configure

The package's `/etc/imagenext/server.toml` (FreeBSD: copy `server.toml.sample`) already has these values; change them
only if yours differ:

```toml
root = "/var/www/html"
listen = "127.0.0.1:8090"
```

Variants and state go to `/var/lib/imagenext/var-www-html/{cache,state}` by default. The package creates
`/var/lib/imagenext`; the unit creates the site's directory with root privileges before the daemon starts and hands
it to the web server's user, which can already read `root` ([Directories](./configuration#directories)).

**A site served by nginx alone on a RHEL-compatible system** has no `apache` user: run the service as `nginx`
(`check` warns when the unit's user does not exist):

```sh
sudo systemctl edit imagenext-server     # add the three lines below, then save
```

```ini
[Service]
User=nginx
Group=nginx
```

```sh
sudo -u www-data imagenext-server check     # RHEL: -u apache (or nginx)
sudo systemctl enable --now imagenext-server
```

## 3. Put it behind the web server

Only image requests go to `imagenext-server`, and only **after the web server's own access rules**: the server reads
any file under `root`, so a directory you protect in the web server (`Require all denied`, Basic authentication, an IP
allow-list) must refuse the request before it is handed over.

nginx, with a fallback that serves the original while `imagenext-server` is stopped (otherwise every image would
answer `502`). Put it in the `server` block, next to `root`:

```nginx
location ~* \.(?:jpe?g|png|gif)$ {
    proxy_pass http://127.0.0.1:8090;
    proxy_set_header Accept $http_accept;
    proxy_intercept_errors on;
    error_page 502 504 = @imagenext_original;
}

location @imagenext_original {
    try_files $uri =404;
}
```

- **`root` belongs in `server { }`.** The fallback inherits it from the `server` block. If `root` is only inside
  `location / { }`, as in FreeBSD's default `nginx.conf`, the fallback uses nginx's built-in root and answers `404`
  while the server is stopped: move the `root` line up into `server { }`.
- **Protected directories need `^~`.** nginx prefers this regular-expression location to a plain prefix location, so
  `location /members/ { deny all; }` would no longer apply to images: write `location ^~ /members/ { … }`
  ([Protected directories](../guide/serve-nginx#protected-directories)).

Apache (`mod_rewrite` and `mod_proxy_http`; Apache has no such fallback, so keep the server running). Use the
directory of the document root, so that `<Directory>` blocks and `.htaccess` files are checked first:

```apache
<Directory "/var/www/html">
    RewriteEngine On
    RewriteRule "\.(?i:jpe?g|png|gif)$" "http://127.0.0.1:8090%{REQUEST_URI}" [P]
</Directory>
```

::: code-group

```sh [Debian / Ubuntu]
sudo a2enmod rewrite proxy_http
# the block above in /etc/apache2/conf-available/imagenext-server.conf, then:
sudo a2enconf imagenext-server
sudo apachectl configtest && sudo systemctl restart apache2
```

```sh [RHEL-compatible]
# mod_rewrite and mod_proxy_http are loaded already.
# the block above in /etc/httpd/conf.d/imagenext-server.conf, then:
sudo apachectl configtest && sudo systemctl restart httpd
```

```sh [FreeBSD]
# in /usr/local/etc/apache24/httpd.conf, uncomment the LoadModule lines of
# rewrite_module, proxy_module and proxy_http_module; the block above (with
# "/usr/local/www/apache24/data") in /usr/local/etc/apache24/Includes/imagenext-server.conf, then:
apachectl configtest && service apache24 restart
```

:::

::: warning Not ProxyPass
`ProxyPass` (also inside `<Location>` or `<LocationMatch>`) hands the request over before Apache maps it to a file, so
`<Directory>` blocks and `.htaccess` files never apply to it: a protected directory's images would be served to
anyone. The `RewriteRule … [P]` in `<Directory>` runs after those checks.
:::

A directory whose own `.htaccess` has rewrite rules (`RewriteEngine On`, as WordPress writes) replaces these rules
there, and Apache serves its images itself, as originals: that keeps an application's own rules in charge. If the
document root's `.htaccess` has rewrite rules, put the two lines (`RewriteEngine On` and the `RewriteRule`) at the top
of that `.htaccess` instead (`AllowOverride FileInfo`).

**SELinux (RHEL-compatible).** The package's policy lets the web server connect to the default port 8090. With
another `listen` port, give that port the same label, or every image answers `502` (`connect() … (13: Permission
denied)` in the error log). `http_port_t` does not help: the web server may not connect to it by default.

```sh
sudo dnf install policycoreutils-python-utils     # semanage; missing on minimal installations
sudo semanage port -a -t imagenext_port_t -p tcp 8091
```

## 4. Verify

```sh
curl -sI -H 'Accept: image/webp' https://example.com/img/photo.jpg | grep -i -E 'content-type|vary'
```

FreeBSD has no `curl` in the base system: `pkg install curl` first (`fetch` cannot send the `Accept` header).

The first request returns the original and converts it after the response; a
request a moment later returns WebP.

## 5. Optional: convert ahead of traffic

```sh
sudo -u www-data imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

`imagenext-batch` is a separate package. The `effective.toml` the server writes at start-up holds the server's settings and
directories, so the batch converts exactly as the server would.

For an origin you cannot change, see [Proxy mode](./proxy). Next: [Configuration](./configuration).
