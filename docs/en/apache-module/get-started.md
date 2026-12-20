---
title: "Getting started"
description: "Install mod_imagenext, enable it in a virtual host and verify it."
---

# Getting started

## 1. Install

Add the pkg.imagenext.net repository first ([Installation](../guide/install)). The package bundles the converter and
needs nothing else.

```sh
# RHEL-compatible
sudo dnf install mod_imagenext
# Debian / Ubuntu
sudo apt install libapache2-mod-imagenext
# FreeBSD (for the ports' apache24)
pkg install ap24-mod_imagenext
```

The package creates `/var/lib/imagenext` (FreeBSD: `/var/db/imagenext`,
[per operating system](../reference/configuration#per-operating-system)). The module and its converter run as the
Apache user (`apache`; `www-data` on Debian / Ubuntu; `www` on FreeBSD): the master process creates each site's directory below it with root privileges at start-up and
hands it to that user.

The package also loads the module, so you only add settings to a virtual host:

| System | `LoadModule` line | Module | Converter |
|---|---|---|---|
| Debian / Ubuntu | `/etc/apache2/mods-available/imagenext.load`, enabled by the package (`a2enmod imagenext`) | `/usr/lib/apache2/modules/mod_imagenext.so` | `/usr/libexec/imagenext/apache/imagenext-convert` |
| RHEL-compatible | `/etc/httpd/conf.modules.d/10-imagenext.conf` | `/usr/lib64/httpd/modules/mod_imagenext.so` | `/usr/libexec/imagenext/apache/imagenext-convert` |
| FreeBSD | `/usr/local/etc/apache24/modules.d/280_mod_imagenext.conf` (installed from its `.sample`, the ports convention for third-party modules) | `/usr/local/libexec/apache24/mod_imagenext.so` | `/usr/local/libexec/imagenext/apache/imagenext-convert` |

## 2. Enable it in a virtual host

Turn it on with `ImageNext On`. Loading the module alone does nothing: the default is Off.

```apache
<VirtualHost *:443>
    ServerName   example.com
    DocumentRoot /var/www/html

    ImageNext On
    # Optional: any other setting, as ImageNext + CamelCase
    # ImageNextPolicy     smallest
    # ImageNextShortCache 5s
    # ImageNextLongCache  1d
</VirtualHost>
```

No other file is needed. The originals are the `DocumentRoot`; variants go to
`/var/lib/imagenext/var-www-html/cache` and records and state to
`/var/lib/imagenext/var-www-html/state`, outside the document root.

```sh
sudo apachectl configtest && sudo systemctl reload apache2   # Debian, Ubuntu
sudo apachectl configtest && sudo systemctl reload httpd     # RHEL-compatible
# FreeBSD (apache24_enable=YES must be set: sysrc apache24_enable=YES)
apachectl configtest && service apache24 graceful
```

`configtest` reports unknown directives and bad values.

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
