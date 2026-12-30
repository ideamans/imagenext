---
title: Security
description: How image/next treats untrusted images, paths, protected directories and files, and how vulnerabilities are handled.
---

# Security

How image/next protects a site by itself. Where it is not recommended, and what the site's owner has to take care of:
[Security notes](./security-notes).

## Untrusted images

Images uploaded to a site are untrusted input.

- **Decoding is memory-safe Rust** (zune-jpeg, png, gif; ICC profiles by moxcms). No C parser reads the
  input bytes. Historic image vulnerabilities (for example CVE-2023-4863 in libwebp's decoder) were in
  decoders.
- **The C encoders only receive decoded pixels**, from our own code.
- **Limits** stop decompression bombs: `max_pixels`, `max_frames`, `max_size`. An animated GIF may also
  composite at most 20 × `max_pixels` in all (frames × screen), and an ICC profile larger than 4 MB is refused: such
  files are served as they are.
- Decoder panics are caught and recorded as `failed`; they never take down a server process.
- A conversion that ends with its process (an encoder crash, the system out of memory) is counted before it starts.
  After three times the image is recorded as `failed` and its original is served, so one image cannot stop the converter for ever.
- Every release runs a mutation test over thousands of corrupted inputs.

## Paths

- Request paths with `..`, encoded `/` or `\`, NUL or control characters are rejected.
- Hidden files and directories are never converted. The server does not serve them either, checking the path as the
  file system resolves it, not only as it is spelled.
- On Windows, names the file system resolves to another file are rejected: short 8.3 names (`GIT~1` is `.git`), names
  ending in a dot or a space, and devices (`CON`, `NUL.png`, `COM1.jpg`). A file whose real name has `~` followed by a
  digit is not converted (IIS still serves it; the image/next server answers `400`).
- `exclude` ignores case on Windows and macOS, as their file systems do.
- An original that is a symlink resolving outside `root` is never converted, so a variant never
  exposes a file the site did not publish under that path.
- The configuration refuses a cache directory equal to the root or above it, and `reset` removes only
  files image/next created.

## Directories handed to the web server's user

Root creates a site's directories and hands them to the user that converts (`prepare`, the modules' master process,
the units' `ExecStartPre`, a batch run as root). That user, or the site's owner, could plant links in those trees, so
root changes owners and modes through open descriptors only:

- symbolic links inside `state_dir` and `cache_dir` are never followed, and files with more than one hard link are
  left alone;
- `state_dir` or a cache directory that is itself a symbolic link is refused (`prepare` fails), unless root placed
  that link (root owns it and the directory holding it). A symbolic link on the way to it is followed only if root
  placed it, or if it leads into another user's directory, as a deploy's `current -> releases/42` does;
- records (`records/`) whose files are links are not opened: the form serves and decides from the files alone;
- as root, a `log.file` that is a symbolic link is written only if root placed the link, and one with several hard links
  never is;
- root reads only settings files it owns that no group or other user can write, in a directory of the same kind
  (like sshd's StrictModes). Otherwise the file's writer could choose the directories root hands over; for a
  module's `effective.toml` (the web server's user writes it) run `sudo -u <web server user> imagenext-batch …` instead.

## Protected directories

image/next is made for public images. **Put every directory whose images are behind access control in `exclude`**
(`exclude = ["members/**"]`): Basic authentication, an IP allow-list, an application's login, anything. Their images
are then never converted and are served as originals, under the same protection as the rest of the directory, on every
web server. This is the one rule to follow; the points below explain why it is needed.

::: warning Variants of protected images
With watch, batch and PHP, the web server's rules send a variant from `imagenext/` in the document root. Whether a
directory's protection is checked before that rewrite depends on the web server and on how the protection is written:
nginx prefers the generated regular-expression location to a plain prefix location such as
`location /members/ { auth_basic …; }`, and IIS runs URL Rewrite before authorization. A protected image that has
a variant may then be sent to anyone. `exclude` avoids the question: without a variant, nothing is rewritten.
:::

- **The generated rules deny direct requests to `/imagenext/`.** Only the internal rewrite from the original's URL
  reaches a variant: an `internal` location in [nginx](../guide/serve-nginx), a `REDIRECT_STATUS` condition in
  [Apache](../guide/serve-apache), a rule on the original URL in [IIS](../guide/serve-iis), and PHP's
  `imagenext/.htaccess`. Rules you write by hand must do the same.

The modules keep variants outside the document root and serve them only in answer to the original's URL, after the
web server's own access checks.

### imagenext-server behind a web server

imagenext-server reads any file under `root` and has no access rules of its own: the web server in front must refuse
a protected request **before** handing it over. The configurations in [Getting started](../server/get-started#_3-put-it-behind-the-web-server)
do:

- **Apache**: a `RewriteRule … [P]` inside `<Directory>` of the document root, which runs after `<Directory>` blocks
  and `.htaccess` files (`Require`, Basic authentication) have been checked. **Do not use `ProxyPass`**, not even
  inside `<LocationMatch>`: it hands the request over before Apache maps it to a file, so no `<Directory>` or
  `.htaccess` rule applies, and a protected directory's images are served to anyone.
- **nginx**: the image `location` is a regular expression, which nginx prefers to a plain prefix location. Declare
  protected directories with `^~` (`location ^~ /members/ { … }`) or repeat the protection in the image location.
- Directories protected by an application (a login checked in PHP) are not seen by these rules: keep their images
  away from the server (a `location ^~` / `.htaccess` of their own that does not proxy), since `exclude` only stops
  conversion and the server would still serve the original.

In **proxy mode** the origin decides: the server sends no cookies and no `Authorization` to it, and passes its `401` /
`403` through; a copy fetched before the origin protected the image is removed at that answer, never served again
([When the origin fails](../server/proxy#when-the-origin-fails)). The origin sees the server, not the visitor, so an origin that allows the
server's address (a private network, an IP allow-list) would let anyone reaching the server fetch what it allows:
route protected paths to the origin directly, not through the server.

## What is never served

Only variants and marks (`cache_dir`) are meant for clients. Everything else image/next keeps lives in the state
directory (`state_dir`): the conversion settings, the records, locks and, for PHP, the log. By default it lies
**outside the document root** in every form, because its contents would tell a visitor more than the site
publishes:

- the records list every image with its size and times;
- the log holds server paths;
- the record database file is as large as its map (`records_map_size_mb`), so fetching it would cost a lot of
  bandwidth.

PHP is the exception, because shared hosting often allows no directory outside the document root: its state
is `imagenext/.state`, and `imagenext/.htaccess` allows only `imagenext.php` and the `.webp` / `.avif` files under
`imagenext/cache/`, and denies everything else. `imagenext/config.php` holds the settings, including the admin
token's hash; a request for it is denied, and even if a server ignored `.htaccess`, PHP would execute the file
(which outputs nothing) rather than show it. The admin page allows 10 wrong tokens per client address (an IPv6
address by its /64) in 10 minutes, so one visitor guessing cannot lock you out. Its setup checks report a
`.state` that every account on the server can write (`0777`): another account could change the settings there.

`imagenext-watch check` and `imagenext-batch check` warn when `state_dir` is inside the document root. If you set it there, deny it in the
web server yourself. See [Cache layout](../reference/cache-layout).

## Metadata

EXIF and XMP are removed from variants. The originals keep them and are still served to clients that accept no variant:
remove GPS positions from the originals themselves. A color profile (ICC) is kept in variants (`icc`).

## Vulnerabilities

The bundled encoders are statically linked. When libwebp, libavif or aom publish a security fix,
image/next releases rebuilt binaries for every form.

Report vulnerabilities privately through GitHub Security Advisories on the repository, not in public
issues.
