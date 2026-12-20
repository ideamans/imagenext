---
title: "Getting started"
description: "Install ngx_imagenext, enable it in a server and verify it."
---

# Getting started

## 1. Install

Add the pkg.imagenext.net repository first ([Installation](../guide/install)). The package bundles the converter and
needs nothing else. It is built for the exact nginx version of your distribution; when nginx is upgraded, upgrade the
module with it (both come from the repositories, so `apt upgrade` / `dnf upgrade` does that).

```sh
# RHEL-compatible
sudo dnf install nginx-module-imagenext
# Debian / Ubuntu
sudo apt install libnginx-mod-http-imagenext
```

On FreeBSD, the module is an archive built for each nginx version of the pkg repository,
`nginx-module-imagenext_<version>_freebsd_amd64_nginx-<nginx version>.tar.gz` under
`https://pkg.imagenext.net/download/nginx-module-imagenext/` ([Archives](../guide/install#archives)). It loads only
into the exact version it was built for: take the one matching `nginx -v`. If there is none for your nginx yet, use
[the Apache module](../apache-module/), [imagenext-watch](../watch/) or [the server](../server/). As root:

```sh
tar xzf nginx-module-imagenext_*_nginx-1.30.9.tar.gz && cd nginx-module-imagenext_*/
install -m 0755 ngx_http_imagenext_module.so /usr/local/libexec/nginx/
install -d -m 0755 /usr/local/libexec/imagenext/nginx /var/db/imagenext
install -m 0755 imagenext-convert /usr/local/libexec/imagenext/nginx/
```

and add `load_module /usr/local/libexec/nginx/ngx_http_imagenext_module.so;` at the top of
`/usr/local/etc/nginx/nginx.conf`, outside every block (only on FreeBSD: the Linux packages load the module
themselves). When `pkg upgrade` brings another nginx, nginx refuses the old module: fetch the archive for the new
version first, or remove the `load_module` line and the `imagenext { }` blocks before upgrading. `INSTALL.txt` in the
archive repeats these steps.

The package creates `/var/lib/imagenext` (FreeBSD: `/var/db/imagenext`,
[per operating system](../reference/configuration#per-operating-system)). The module and its converter run as the nginx user (`nginx`; `www-data` on
Debian / Ubuntu): the master process creates each site's directory below it with root privileges at start-up and
hands it to that user.

## 2. Enable it in a server

On Linux, the package already loads the module (Debian / Ubuntu: `/etc/nginx/modules-enabled/50-mod-http-imagenext.conf`;
RHEL-compatible: `/usr/share/nginx/modules/mod-http-imagenext.conf`), so do not add a `load_module` line: loading it
twice makes `nginx -t` fail with `module "ngx_http_imagenext_module" is already loaded`. Add an `imagenext { }` block
to the `server`. An empty block enables it with every default.

```nginx
http {
    server {
        server_name example.com;
        root /var/www/html;

        imagenext {
            # Optional: any other setting
            # policy      smallest;
            # short_cache 5s;
            # long_cache  1d;
        }
    }
}
```

**`root` belongs in `server { }`**, as above: the module reads it from the `server` block. FreeBSD's default
`nginx.conf` sets it only inside `location / { }`; move that line up into `server { }`, or `nginx -t` stops with
`imagenext: no root`.

No other file is needed. The originals are the server's `root`; variants go to
`/var/lib/imagenext/var-www-html/cache` and records and state to
`/var/lib/imagenext/var-www-html/state`, outside the document root.

```sh
sudo nginx -t && sudo systemctl reload nginx
```

`nginx -t` reports unknown settings and bad values.

## 3. Verify

```sh
curl -sI -H 'Accept: image/webp' https://example.com/img/photo.jpg | grep -i -E 'content-type|vary'
```

FreeBSD has no `curl` in the base system: `pkg install curl` first (`fetch` cannot send the `Accept` header).

The first request returns the original and converts it after the response; a request a moment later returns WebP.
A page with many images takes a few views: the module runs at most `jobs` converters at a time (default 1) and starts
none while they are busy, so each view converts some of the images and the next views convert the rest. To convert
existing images ahead of traffic, add [imagenext-batch](../batch/) ([With imagenext-batch](./operations#with-imagenext-batch)).

Next: [Configuration](./configuration).
