---
title: "Configuration"
description: "imagenext/config.php, the PHP array that holds imagenext-php's settings, the generated .htaccess rules and how imagenext-php protects its own files."
---

# Configuration

## config.php

The settings are in `imagenext/config.php`, a PHP file that returns an array:

```php
<?php
return [
    // imagenext-php only
    'admin_token_sha256' => 'b52a...04',   // from imagenext-batch gen admin-token
    'background'         => 'auto',
    'serve'              => 'php',

    // common settings
    'policy'      => 'webp',
    'min_saving'  => 0.05,
    'exclude'     => ['private/**'],
    'short_cache' => '5s',
    'long_cache'  => '1d',
    'jobs'        => 1,
    'webp'        => ['quality' => 80],
    'avif'        => ['preset' => 'balanced', 'quality' => 60],
    'log'         => ['level' => 'info'],
];
```

Why PHP and not a TOML file like the batch and the server:

- PHP runs from scratch on every request, so the settings are read on every request that reaches
  `imagenext.php` (by default every image request). `config.php` is a plain `include` (kept by the opcode cache where it is enabled); a TOML file
  would have to be parsed by PHP code each time.
- Opened directly from a browser, `config.php` outputs nothing: PHP runs it, and it only returns an array. The admin
  token's hash is never shown even if the `.htaccess` protection is missing.
- A syntax error does not break the site: `imagenext.php` catches the `ParseError` (and, from a shutdown function,
  the errors PHP cannot catch, such as `[,]` or a redeclared function), serves the originals unchanged and logs the
  error (`imagenext/.state/log/imagenext.log`).

Unknown keys are errors too: the originals are served and the error is logged, and `?setup` shows it.

## imagenext-php settings

| Key | Default | |
|---|---|---|
| `admin_token_sha256` | required | Hash of the token for `?setup` and `?status`. Without a valid hash the settings are incomplete: images are served as originals until it is set. To lock the admin pages, replace it with a new hash and forget the token; never leave it empty. |
| `background` | `'auto'` | `auto`: start the converter after responses when the host allows it; `off`: never (use cron or CGI). |
| `serve` | `'php'` | `php`: every image request goes through `imagenext.php`, which picks up a replaced original on its next request; `direct`: Apache sends existing variants itself ([below](#serve)). |

Everything else is common to every form, with the same names and values written as a PHP array:
[Configuration](../reference/configuration). `root` is not needed: it is the directory above `imagenext/`.

## Directories

```text
/public_html/                     root (the directory above imagenext/)
└── imagenext/
    ├── imagenext.php
    ├── config.php                settings
    ├── .htaccess                 allows only imagenext.php and the variants
    ├── bin/<platform>/imagenext-batch   the bundled converter: linux-amd64, linux-arm64, freebsd-amd64
    ├── cache/                    cache_dir: variants
    └── .state/                   state_dir: records, locks, effective.toml, log/imagenext.log
```

The cache stays inside the document root so that `'serve' => 'direct'` works (Apache then sends variants without PHP).
Paths in `cache_dir` and `state_dir` may be changed; keep `cache_dir` inside the document root for `direct` (with
`php` it may be anywhere PHP can read), and keep `state_dir` where it cannot be downloaded. See [Cache layout](../reference/cache-layout).

Files are written by the PHP user as `file_mode` (default `0644`) and directories as `dir_mode` (default `0755`);
`group` sets a shared group ([Permissions](../reference/configuration#permissions)). On shared hosting, where PHP and
Apache run as the same user, the defaults are right.

## How the converter gets the settings

Before it starts the bundled `imagenext-batch`, `imagenext.php` writes `imagenext/.state/effective.toml` from
`config.php` whenever the two differ. The converter reads that file, so `config.php` is the only
file you edit. A cron line or a [CGI script](../batch/cgi) uses the same file:
`imagenext/bin/linux-amd64/imagenext-batch run --config imagenext/.state/effective.toml` (the binary of your host's
platform; the setup page shows the line). The file names `log` → `file`, so the converter logs to
`imagenext/.state/log/imagenext.log` too. It also carries `serve`, so it shows the serving mode in effect (the
converter itself does not use it). It never carries `admin_token_sha256`: that hash signs the admin login, so it stays
in `config.php`, which PHP executes and never sends.

## Changing settings {#changing-settings}

Edit `config.php` and upload it; nothing else is needed. Most settings take effect on the next request. The
conversion settings (`policy`, `min_saving`, `extensions`, `icc`, `webp`, `avif` except `threads`, and the limits)
change what the variants look like, so the cache must be built again
([Settings that require a reset](../reference/configuration#settings-that-require-a-reset)). `imagenext.php` does
that by itself, as the other forms do:

1. The next image request finds `effective.toml` newer than `.state/settings` (the settings the cache was built
   with). That costs one more `stat`; once the settings are confirmed, requests no longer ask.
2. Until the bundled converter has looked, and while it rebuilds, no old variant is sent: requests get the original
   with the short cache.
3. After that response the converter checks the settings (`imagenext-batch status`). If only other settings changed
   (`short_cache`, `jobs`, `log`, …), the variants are served again at once. If the conversion settings changed, it
   logs `config.stale`, resets the cache (`reset`) and converts every image again in the background (`run`, in
   slices of 20 seconds), one rebuild at a time (`.state/rebuild.lock`). Images are served as variants again as soon
   as each is converted; requests for images not done yet also convert them, as on a first request.

`?setup` and `?status` show *Rebuilding the cache (n of m images done)* meanwhile. With `'serve' => 'direct'` Apache
sends existing variants without PHP, so open `?status` after the upload to start the rebuild (or wait for a request
of an image without a variant). With `'background' => 'off'`, or where PHP may not start programs, nothing is rebuilt
after requests and the old variants are still served: click *Convert now*, which resets the cache first when the
conversion settings changed.

## Serving: php or direct {#serve}

| | `'serve' => 'php'` (default) | `'serve' => 'direct'` |
|---|---|---|
| Who sends a variant | `imagenext.php` | Apache, without PHP |
| An original replaced under the same name | converted again on its next request (the original is sent until then) | the old variant is sent until *Convert now* or cron converts it again |
| PHP runs for | every image request | images without a variant (or a mark) only |
| Cron | optional (removes variants of deleted originals, converts images nobody requested) | recommended, for replaced images |

`php` notices a replaced original because its modification time differs from the variant's. A replacement that keeps
exactly the same modification time (a copy that preserves times, `touch -r`) is not noticed by PHP; `imagenext-batch run`
(cron, *Convert now*) catches it through its records when the size differs ([Operations](./operations#conversion)).

**Choose `php`** unless the host limits PHP. Each image request runs a short script (config.php from the opcode
cache, a few `stat` calls, no database); it costs a fraction of a millisecond over a static file, but it occupies a PHP
process while the image is sent. Shared hosts cap concurrent PHP processes (PHP-FPM `pm.max_children`, LiteSpeed /
CloudLinux limits such as "entry processes"): a page with many images, or a burst of visitors, can reach the cap, and
the host then answers slowly or with `503` / `508` errors. **Choose `direct`** on such hosts, or when images are
rarely replaced under the same name; then add the cron line, or click *Convert now* after replacing images.

Generate the `.htaccess` block again after changing `serve`: the setup page shows it as outdated.

## The rules

The setup page shows the block for your paths, between `# BEGIN image/next` and `# END image/next`. With
`'serve' => 'php'` it hands every existing image to `imagenext.php`, except excluded paths and names with a dot
segment. In short:

```apache
RewriteCond %{REQUEST_METHOD} ^(?:GET|HEAD)$
RewriteCond %{REQUEST_FILENAME} -f
RewriteCond $1 !(?:^|/)\.
RewriteRule ^(.+\.(?:jpg|jpeg|png|gif))$ /imagenext/imagenext.php [NC,L]
```

Apache checks a directory's access rules (`Require`, Basic authentication, `<Files>`) before it applies this rewrite,
so an image in a protected directory gets `401` / `403` as before and never reaches PHP. A subdirectory whose own
`.htaccess` has rewrite rules is not handed over (mod_rewrite does not inherit the parent's rules by default): Apache
serves its images as before, without variants.

The block ends in `[L]`, so rewrite rules below it never see the images it hands over. A rule that only refuses
(hotlink protection with `RewriteCond %{HTTP_REFERER}` … `[F]`, as cPanel writes it, or `[G]`) must therefore stay
**above** the block, or it stops working for images; the setup page accepts such rules above it and flags any other
rule there. The same holds for `'serve' => 'direct'`.

With `'serve' => 'direct'` the block serves existing variants like the [Apache (.htaccess)](../guide/serve-apache)
form, sends the original itself when every format is done (a variant or a mark exists), and routes the remaining
image requests to `imagenext.php`. For `policy = 'webp'` in `/home/you/public_html`:

```apache
RewriteCond %{HTTP_ACCEPT} image/webp(?![^,]*;\s*q=0(?:\.0*)?\s*(?:,|$))
RewriteCond %{REQUEST_FILENAME} -f
RewriteCond "/home/you/public_html/imagenext/cache/$1.webp" -f
RewriteRule ^(.+\.(?:jpg|jpeg|png|gif))$ /imagenext/cache/$1.webp [NC,T=image/webp,E=IMAGENEXT_VARIANT:1,L]
# … the original when every format is done …
RewriteCond %{REQUEST_FILENAME} -f
RewriteRule ^(.+\.(?:jpg|jpeg|png|gif))$ /imagenext/imagenext.php [NC,L]
```

Paste the block the page shows rather than these excerpts: it holds the URL of a site in a subdirectory, `exclude`
and, for `direct`, the absolute path of `cache/`, `Vary: Accept` and, when `long_cache` is set, `Cache-Control` for
what Apache sends. `.htaccess` can test that a variant exists, not that it is current: that is why `direct` keeps an
old variant after an original is replaced under the same name ([Operations](./operations#conversion)).

## Protected files

`imagenext/.htaccess` allows only two kinds of request: `imagenext.php`, and `.webp` / `.avif` files under `cache/`
reached through the `direct` rules above (a `REDIRECT_STATUS` condition denies a URL that asks for `/imagenext/cache/…` directly).
Everything else in `imagenext/` is denied: `config.php`, `bin/`, `.state/` (records, `effective.toml` and the log),
and any other file in `cache/`. `config.php` is safe even where `.htaccess` is ignored, because PHP executes it
instead of sending it. `imagenext.php` itself sends images only (`.jpg`, `.jpeg`, `.jpe`, `.jfif`, `.png`, `.gif`):
whatever route reaches it, it never sends a script or another file of the site.

::: warning Hosts that ignore .htaccess
Where `.htaccess` files are ignored (nginx with PHP-FPM, Apache with `AllowOverride None`), `.state/` can be downloaded:
its log lists your images and the absolute paths of the site. Deny it in the web server's own configuration
(nginx: `location ^~ /imagenext/.state/ { deny all; }`), or set `state_dir` to a directory outside the document root.
The *Test* button of the setup page checks it from your browser. The hash of the admin token is never written to
`.state/`; it stays in `config.php`.
:::

The same file sets `ap_trust_cgilike_cl` for `imagenext.php` (with mod_env). Under PHP-FPM and other FastCGI setups,
Apache 2.4.59 and later otherwise drop the `Content-Length` a script sends and answer chunked; `imagenext.php` sends
the exact length of every image (and of each range), so browsers and CDNs see the size of the file as they would for a
static one. Where mod_env is missing the images are still served, chunked.

## Protected directories

::: warning
Variants live under the document root. If a directory is protected (Basic authentication, an IP allow-list, a CMS
login), its variants must not be reachable around that protection, as `/imagenext/cache/members/a.jpg.webp`. The
generated `imagenext/.htaccess` denies such direct requests; if you write or change the rules by hand, keep that
condition. Better, put protected directories in `exclude`: their images are then served as originals, under the same
protection.

```php
'exclude' => ['members/**'],
```

See [Protected directories](../operations/security#protected-directories).
:::
