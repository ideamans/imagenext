# CLAUDE.md - image/next

Monorepo of image/next, "Next-generation images for every small site" (ja: すべての小規模サイトを次世代画像に):
an open-source project that brings small web servers and shared hosting to serving WebP / AVIF. One conversion core,
six products fitted to kinds of web server (batch, PHP, watch, Apache and nginx modules, server); installing one is enough. English is the project language.
The design notes and the decisions behind them are kept outside this repository.

## Layout

| Path | What |
|---|---|
| `crates/imagenext-codec` | JPEG/PNG/GIF -> WebP/AVIF. The only crate so far |
| `crates/imagenext-codec/deps/{libwebp,libavif,aom}` | Pinned git submodules (1.6.0 / 1.4.1 / 3.13.2), built by `build.rs` with CMake |
| `crates/imagenext-codec/csrc` | Thin C shims over the encoders. They take decoded pixels only |
| `crates/imagenext-core` | Config (flat keys, `Form`, per-form / per-OS defaults, `Input::set` for directives), `effective.toml`, durations / sizes / modes, cache layout (variants, marks), fingerprints, optional LMDB records, `<state_dir>/settings`, Accept, the serve decision, locks and slots, permissions, `min_free`, `prepare`, the shared log. **No codec dependency** (the Apache / nginx modules link it) |
| `crates/imagenext-worker` | Conversion (`convert`, `convert_now` within the slots), adoption, batch under `worker.lock`, prune, reset, stats. Writes files first, then the record |
| `modules/nginx` | nginx dynamic module (ngx-rust, links core; outside the cargo workspace). `build.sh <distro>` builds the `.so` in that distro's container against its exact nginx version; `config` forces the `ngx-release` profile and Linux `-DMDB_USE_SYSV_SEM` (same LMDB lock format as the static musl converter). Package snippets in `packaging/files/nginx/`; the package loads the module, so docs never add `load_module`. **Never use ngx-rust's bit field accessors of `ngx_http_request_t`** (`set_allow_ranges`, `header_only`, …): they are off by two bits on nginx >= 1.29; read and write them through `src/bits.c` |

## Rules that are easy to break

- **No C code may parse untrusted bytes.** Input is decoded by zune-jpeg / png / gif in Rust;
  the shims receive pixels. Do not add a C decoder (libjpeg, libpng, giflib, libwebp's imageio)
  to the conversion path. libwebp / libavif decoders are used only in `inspect` (our own output).
- **Settings mirror cwebp / gif2webp / avifenc.** When changing an encoder field, keep it equal
  to what the CLI sets for the documented command line (see the doc comments in `csrc/*.c` and
  `src/avif.rs`), then rerun the equivalence tests against modernimage-lite.
- **The GIF path is a port of libwebp's `examples/gifdec.c` + `gif2webp.c`** and is expected to
  produce frames identical to `gif2webp`. Keep `src/gif.rs` in step with the bundled libwebp.
- **PNG -> WebP is lossless by default** (`webp.lossless_png = true`, `cwebp -lossless`; decided 2026-12-25, #13):
  PNGs are mostly screenshots, diagrams and text. Lossy is the option. JPEG -> WebP lossy, GIF -> WebP always lossless,
  every AVIF lossy. Tests that need a rejected PNG (a `.none` mark) set `lossless_png = false`.
- **16-bit PNG:** WebP takes 8-bit (`decode_still`), AVIF takes 16-bit (`decode_still_high_depth`)
  and encodes at 12 bits for presets with depth 0, as avifenc does. Mixing them up costs 3x size.
- **The output must look like the original in a browser** (`VARIATIONS.md` is the matrix; keep it
  and `tests/variations.rs` in step). Orientation (JPEG EXIF, PNG eXIf) and CMYK / gray profiles and
  PNG gAMA + cHRM are baked into pixels in `src/decode.rs`; only an RGB ICC may be embedded. Never copy
  a CMYK or gray profile into the output (it is invalid on RGB data).
- **When in doubt, refuse.** Return `Error::Unsupported` for inputs that cannot be converted
  faithfully (the caller serves the original). zune-jpeg mis-decodes sampling factor 4 silently,
  so `decode_jpeg` checks the SOF itself; re-test before relaxing that check after a zune upgrade.
- **Size limits** (`min_size` `"5KB"`, `max_size` `"10MB"`, sizes with units, `"0"` = none) are checked by the worker before
  reading the original: outside them = `Outcome::Unsupported` (reason starts `size `) and a `.none` mark, never a failure.
  Part of `conversion_hash`. Tests whose fixtures are tiny set `min_size = "0"` (the integration `DEFAULTS` do).
  Server proxy mode stores copies up to `max_size`, or 64 MB when it is `"0"` (`copy_limit`).
- **Windows path aliases are refused** (`layout::windows_alias`, Windows only): 8.3 short names (`~` + digit), a trailing
  dot or space, device names. Hidden-segment checks look at the spelling, and Windows would resolve those to another
  file. `exclude` ignores case on Windows and macOS (`Scope::new`); the server's `serve_pass` also checks the resolved path.
- ICC profiles are parsed by moxcms (pure Rust). Do not add lcms2 or another C CMS. Profiles over
  `MAX_ICC_BYTES` (4 MB) are refused (a PNG iCCP inflates to hundreds of MB); an animation composites at most
  `ANIMATION_BUDGET` (20) × `max_pixels` in all (frames × screen); `avif::encode` refuses sides over 65536 / `int`.
- **Upgrades must take effect without a hand** (docs `operations/upgrades#automatic-updates`, unattended-upgrades and
  dnf-automatic). Programs `try-restart` their service; a module package reloads the running web server after a
  configuration test (`packaging/release/package-module.sh`): Apache gracefully, nginx with its **online upgrade**
  (`invoke-rc.d nginx upgrade` / `nginx-upgrade`), never `nginx -s reload`, which keeps the module loaded first
  (tested). Security releases get an advisory in `$PKGSITE_IN/.advisories/` so dnf's `updateinfo` marks them
  (`packaging/pkgsite/README.md`). Keep these when changing packaging.
- **Every AVIF preset uses `--autotiling`** (8 tiles at most in practice). Never a fixed tile grid: aom crashes above
  512 tiles (`MAX_TILES`) with several threads, as `fast` did with 64 x 64 until 1.0.3 (decided 2026-12-30).
- Bumping a submodule changes output: update `versions()` in `src/lib.rs`, the README tables and
  rerun the equivalence tests.

## Who it is for

**Not recommended on large servers, nor on sites where an unspecified number of people can upload images** (decided 2026-12-29).
Keep it said in the READMEs, `guide/index`, `guide/choose-a-form`, `operations/security-notes` (the owner's part; `operations/security`
is what image/next does itself), SECURITY.md and each `llm.md`. A server running `x.php.jpg` as PHP is the site's responsibility.

## Documentation site (`docs/`)

VitePress 2 + vitepress-daisyui-theme, English (`/en/`) canonical, Japanese (`/ja/`) follows.
**Manual-driven development:** the manual describes the behavior before it is built. Every form is released
(1.0.0, 2026-12-21): pages carry no "Planned" notice. A feature not built yet is described as such in plain words
(e.g. "winget, Chocolatey and Scoop packages are planned"), never as a page-wide notice.

- **Documentation per form.** The header has seven entries, forms in order of ease of installation: Common, Batch, PHP,
  Watch, Apache module, nginx module, Web server. List forms in that order everywhere (nav, tables, README). Each
  form is one section (`batch`, `php`, `watch`, `apache-module`, `nginx-module`, `server`) holding
  everything that form needs. A reader who chose a form never needs another form's pages, nor to leave the
  section: the common documents a form relies on (install, configuration file, serving rules, policies, CDN,
  cache layout, logging, upgrades, troubleshooting, security, …) are **copied into the form section**
  (`/ja/batch/install`, `/ja/batch/config-file`, …). The text is written once, in the **common sections** (guide,
  reference, conversion, operations, project; one shared sidebar under "Common"); a form lists the keys it needs
  (`common` in `structure.ts`, keys in `COMMON`) and `docs/<locale>/[form]/[page].md` (a dynamic route) includes the
  common page with `<!--@include: -->`. On form pages, links to a copied common page go to the copy
  (`plugins/localize-links.ts`); write links to the common page as usual (`../guide/install`). Copies carry
  `search: false`, so search lists each common page once. Do not put form-specific steps in common pages, nor
  repeat common specifications in form pages by hand.
  - Watch (`imagenext-watch`) and Batch (`imagenext-batch`) serve the same way: the web server's own rules serve
    `<root>/imagenext/` variants. Those rules are common pages (`guide/serve-nginx`, `serve-apache`, `serve-iis`), linked
    from both sidebars. Recommend watch where a service can run; batch (cron, deploys, a CGI **example** the user
    writes themselves, converting on another machine) where it cannot, e.g. shared hosting. There is no CGI product.
  - Web server is `imagenext-server`, local mode or proxy mode (`[server] origin`). There is no separate proxy.
- **Every package works on its own; combining packages adds features.** Never make one package require
  another. The modules bundle their own converter (`/usr/libexec/imagenext/<apache|nginx>/imagenext-convert`, one per module so both packages install side by side) and start it after a
  response, as PHP starts its bundled `imagenext-batch`; they need no `imagenext-watch`. imagenext-batch
  next to a module only adds `run` / `status` / `explain` / `reset`. PHP and the modules do not follow deleted
  originals (cleaning is an enhancement: `imagenext-batch run`, or the proposed `imagenext-cleaner`).
- **No queue: serve the original now, convert after the response.** Server, PHP and the modules all send the
  original with the **short cache** (`short_cache`, `"5s"`) and convert that image once the response
  is sent (server: its worker threads; PHP / modules: their bundled converter, `jobs` slots, nothing
  when busy). Variants and final originals get the **long cache** (`long_cache`, `"1d"`). The short
  cache is what brings the client (and a CDN) back for the variant. The queue and `drain` are gone from the
  code; `Worker::convert_now` is the after-response conversion.
- **Freshness**: the local forms (PHP, modules, server in local mode) `stat` the original on every request and
  have no `revalidate`. PHP does so because its generated `.htaccess` hands every existing image to `imagenext.php`
  (`'serve' => 'php'`, the default; a PHP-only key in `KEYS`, written to `effective.toml` like `background`). `'serve' => 'direct'` keeps the
  old rules (Apache serves variants by existence; replaced originals wait for cron / *Convert now*): document both.
  PHP compares mtimes only: a same-mtime replacement is not noticed (documented). **Nothing from a request ever reaches a command line** (as PHPWebP): the path goes to `imagenext-batch convert --stdin` through `.state/requests/<random>.req`, which the spawning shell opens as stdin and removes; every argument is a fixed word or a path the script made. Do not add request-derived arguments, even quoted. PHP rebuilds a stale cache itself like the other forms: `<state_dir>/settings` older than `effective.toml` (one extra `stat`) = unchecked → originals with the short cache, then after the response `status --json` (current: touch `settings`; stale: background `sh` job `reset --yes` + `run` slices under `.state/rebuild.lock`, kept on failure = retry after 5 min); *Convert now* resets first; `background = off` keeps old variants until *Convert now*. `imagenext/.htaccess` sets
  `ap_trust_cgilike_cl` for `imagenext.php`, or Apache >= 2.4.59 drops its `Content-Length` under PHP-FPM. Only proxy mode has it (default `"1h"`): within it the copy is fresh; after it the next request
  revalidates with the origin *before* responding (not stale-while-revalidate). `304` serves the variant; a changed
  original is handled like a first request (original with the short cache, convert after the response).
- **Files first, records on top.** Every form decides from the files alone: variants and empty marks
  (`a.jpg.avif.none` for rejected / unsupported / failed) carry the original's mtime, fresh while it is
  *equal*. LMDB records (`records = "auto"`) are optional: server, modules and imagenext-batch use them
  for precision (size, ns time, inode), one lookup instead of a `stat`, notes and fast `status`; any failure
  falls back to the files. PHP's `.htaccess` and config-only forms never need them.
  Files are written before the record (a failed record write undoes nothing), and an opened variant is checked
  with `fstat` against the original's mtime, so a wrong record (LMDB has no checksums) never serves an old one.
- **No `Cache-Control` by default.** `short_cache` / `long_cache` are unset by default; users set both
  when a CDN or caching proxy sits in front. Diagrams and form pages do not show `max-age`.
- **Proxy errors**: with a copy, an origin error serves the copy; without one, the origin's response passes
  through (`502` unreachable, `504` after `origin_timeout`). `404`, `401`, `403`, `410` remove the copy and its variants
  (never serve a copy past a refusal). Errors and those are remembered for `error_cache`. Remembered replies drop `Set-Cookie`
  (at most `MAX_REMEMBERED`); the origin is asked for the canonical path of the copy (`canonical_path`: a spelling
  like `%61` must not store bytes under another URL's key); no new copy below `min_free`, nor of replies marked `private` / `no-store` (`not_for_sharing`). Proxy mode relays images only:
  a path whose extension is not in `extensions` gets 404 without asking the origin (`not_an_image`, D-19). An origin's body goes
  to a `perms::TempFile` as it arrives (`WRITE_CHUNK`, never collected in memory) and is compared with the old copy in
  parts; remembered errors and fresh copies are answered before any lock, then one lock per copy (`lock_key`) while the
  origin is asked (no shared stripes: a slow image must not delay others). Only images are relayed: `proxy::kind`
  (`Content-Type`, else the first bytes) and `under_an_image`; `CopyMeta::path` keeps spellings apart where the file system ignores case. The server adds
  `X-Content-Type-Options: nosniff` to every response (`net::handle`).
- **Locks are optimistic** (simple converter): a rare double conversion is harmless (temp file + rename). Holders
  (worker.lock, slots) refresh the lock's time every minute and record PID and host; a lock not refreshed for 5 minutes,
  or whose PID is gone on the same host, is taken over (`lock.stale`).
- **Operations rules**: owner = the running user; `group`, `file_mode` (`0644`), `dir_mode` (`0755`) are applied with
  chmod/chgrp before the rename (never umask-dependent); `state_dir` is always `0660` / `2770` (setgid best-effort: `0770` where
  refused, e.g. `RestrictSUIDSGID=yes`; `prepare` touches only what differs, mode before owner, so `httpd_t` needs no
  `fowner` / `fsetid`). `min_free` (`"1GB"`,
  sizes in KB/MB/GB, 1024-based) stops conversions while free space is low (`disk.low`); converters check before each
  image, watch once a minute, server and modules once every 100 image requests, PHP before starting its converter.
  Variants in the document root bypass the protection of their directory: the generated rules deny direct
  `/imagenext/` requests (`.htaccess`: also without mod_rewrite, `RedirectMatch 404` under `<IfModule !mod_rewrite.c>`), and protected directories go in `exclude`. Deploys with `rsync --delete` / `git clean` delete
  `<root>/imagenext`: always say so where deploys are described. RHEL packages (modules, server) ship an SELinux policy
  (`packaging/files/selinux/`: `imagenext_var_lib_t` on `/var/lib/imagenext` for `httpd_t`, tcp 8090 as `http_port_t`;
  each rpm ships its own copy `/usr/share/selinux/packages/imagenext/<pkg>/imagenext.cil`; `%post` / `%postun` load
  the highest `policy version`, the last erase removes it: bump `policy_module(imagenext, x)` when it changes). Module packages warn on removal when the
  web server's configuration still uses their directives. Several servers behind a load balancer are out of scope.
- **Every package is released together, at one version** (decided 2026-12-24; tag `v<version>`, one GitHub release
  "image/next <version>", archives still under `download/<package>/<version>/`; 1.0.0 and 1.0.1 were tagged
  `<package>-v<version>`). A release rebuilds and publishes all six even when one did not change (its CHANGELOG line
  says so); `packaging/release/bump.sh` sets every version, `check-version.sh` refuses a mismatch,
  `release-all.sh` and `tag.sh` do the rest (`packaging/release/README.md`). Packages sharing a cache still agree on
  the **cache layout** (`LAYOUT_VERSION` in `<state_dir>/settings`), not on a release: same layout = compatible, so
  a site that upgraded one package and not another keeps working. A package never migrates a cache (only
  `reset` writes a new layout); one that finds an unknown layout serves originals, converts nothing and logs
  `cache.layout`. `version` prints the package, core and layout versions. Never write "keep them on the same release".
- **`imagenext-watch` is its own package** (not a batch command): a service that converts on change notifications and
  runs inventories right after start and on `inventory` (cron expression, `@daily`, or an interval like `"4h"`), so no
  cron. It always reads `/etc/imagenext/watch.toml` (flat `inventory`, `settle`), has `check`, `gen nginx|htaccess|iis|
  systemd`, `service install|uninstall` (archives, Windows), `prepare`, `status`, and rebuilds the cache itself when the conversion settings changed.
  `imagenext-batch` is one-shot only (`run`, `convert`, `status`, `explain`, `check`, `reset`, `gen`; no `watch`, no
  `service`) and also runs from `--root [--cache] [--state]` alone. Inventories stay mandatory: NFS / SMB send no
  notifications, inotify has a per-directory limit and queues overflow.
- **Configuration: same settings, per-form syntax, per-form defaults, no shared file.** Keys are flat and identical
  everywhere (`root`, `cache_dir`, `state_dir`, `policy`, `min_saving`, `short_cache`, `jobs`, `records`, …; only `webp`,
  `avif`, `log` are groups). Watch: `/etc/imagenext/watch.toml`; batch: `/etc/imagenext/batch.toml`; server: `/etc/imagenext/server.toml` (TOML);
  PHP: `imagenext/config.php` returning an array (PHP runs from scratch per request; catch `ParseError`); Apache: one
  directive per line, `ImageNext` + CamelCase (`ImageNextPolicy webp`), `ImageNext On|Off` default Off, paths only in
  server / vhost; nginx: an `imagenext { }` block in a `server` (empty = enabled with defaults), nested `webp { }`,
  `imagenext off;` only in a `location`. Never write "one file configures every form", `[source]`, `[cache] dir`,
  `cache.dir`, `ImagenextConfig` or `imagenext_config`. Spec: `docs/en/reference/configuration.md`.
  - **Modules own the web server interface** (parsing directives, inheritance) and hand a struct to the linked core,
    which validates it and writes `<state_dir>/effective.toml` for the bundled converter; PHP writes the same file
    from `config.php`. `imagenext-batch run --config <state_dir>/effective.toml` maintains a module's cache.
  - **Only what a web server serves goes into the document root** (`cache_dir` of watch, batch and PHP). `state_dir`
    (settings, `effective.toml`, `records/`, locks, slots, PHP log) is never served. It belongs to the **site**, not the
    package: default `/var/lib/imagenext/<site>/state` for every package (`<site>` = root path with `-`), so packages on
    one site share locks and records; `settings` records its `cache_dir` and a mismatch is refused (`state.mismatch`).
    Packages create `/var/lib/imagenext` (root); a site's directory is made with root privileges and handed to the
    converting user (module master, the server and watch units' / rc.d scripts' `ExecStartPre=+… prepare`, `service install`, batch as root).
    **Root never changes a path in those trees**: `prepare` / adoption / `perms::fix` go through `safefs` (descriptors,
    `openat` + `O_NOFOLLOW`, skip links and hard-linked files, `open_dir_for_root` follows only root's links or links
    into another user's directory); LMDB is not opened when `records/` holds links (`meta::check_store_files`). The
    web server's user owns `state_dir`: a path-based `chown` there was a root exploit (`state/x -> /etc/shadow`).
    Server / modules keep variants in `/var/lib/imagenext/<site>/cache`. PHP `imagenext/.state` behind its
    `.htaccess` allow-list (ignored on nginx + PHP-FPM / `AllowOverride None`: documented, deny it in the server). Records list
    every image and the LMDB file is as large as its map: never expose them. PHP never writes `admin_token_sha256` to
    `effective.toml` (the hash signs the admin cookie: a copy in `.state` would be as good as the token), and
    `imagenext.php` sends image extensions only (`INX_INPUT_EXTENSIONS`), whatever route reaches it. Admin login failures count per client
    (`inx_client_key`: address, IPv6 by /64); the setup checks flag a world-writable `.state` (never advise `0777`).
  - Apache `.htaccess` / `<Directory>` take only site choices: paths, permissions, resources (`jobs`, `avif.threads`,
    `max_*`, `min_free`), records and `log.*` are server / vhost only (`config::server_config_only`).
  - Modules handle only requests whose extension is in `extensions`, `GET`/`HEAD`, served as static files; everything
    else passes after one string comparison, with no `stat` and no headers.
  - Naming: product "image/next", id `imagenext` (packages, paths, nginx directives), `ImageNext` where case separates
    words (Apache directives, type names).
- **Root reads only trusted settings** (`config::refuse_untrusted_as_root`, StrictModes): as root, a settings file or its
  directory not owned by root, or writable by group / others (sticky directories excepted), is a config error (exit 2).
  Docs say `sudo -u <web server user> imagenext-batch …` for a module's `effective.toml`.
- **Units are sandboxed** (`gen::HARDENING`, the packaged units): NoNewPrivileges, PrivateTmp, ProtectKernel*, RestrictNamespaces,
  LimitNOFILE=65536 and more. Never `ProtectSystem` in watch / batch units (cache_dir in a document root under `/usr`,
  e.g. `/usr/share/nginx/html`); the server keeps `ProtectSystem=full` (its cache is under `/var/lib`).
- **Commands that change the system** (`service install` / `uninstall` of watch and server, `reset`) all go:
  show the plan → `Proceed? [y/N]` → check every step (root / Administrator, systemd / service manager, config, the
  service user's access, no foreign unit of that name, lock) → act only if all pass, else change nothing and exit `5`;
  a step failing after the checks undoes what was done (exit `1`). `--yes` skips the question, `--dry-run` plans and
  checks only; no terminal and no `--yes` prints the plan and stops. Spec: `docs/en/reference/system-changes.md`.
  Commands that only print or convert never ask.
- **Durations take a unit**: `s`, `m`, `h`, `d`, combinable (`"1h30m"`); no unit means seconds. Keys and
  options are named for what they are, not the unit (`short_cache`, `long_cache`, `revalidate`, `--max-time`;
  never `*_seconds` / `--max-seconds`). Write defaults with units (`"5s"`, `"1d"`, `"5m"`).
- **image/next runs as the web server's (Apache's) user on every OS**: Debian/Ubuntu `www-data`, RHEL `apache` (nginx
  sites: a systemd drop-in `User=nginx`), FreeBSD `www`, Windows `LocalService`. No dedicated `imagenext` user; never
  write `User=imagenext` or `sudo -u imagenext`. `group` / `file_mode` matter only when another user converts.
- **Four OSes, their package managers, upstream as the goal**: Linux (apt / dnf at pkg.imagenext.net, AUR), FreeBSD
  (pkg repository at pkg.imagenext.net), macOS arm64 (Homebrew tap `imagenext/tap`), Windows (winget, Chocolatey, Scoop);
  promotion into Debian, Fedora/EPEL and FreeBSD ports is a goal, never written with a date. Paths in
  the manual are Linux; the per-OS table is `reference/configuration#per-operating-system` (FreeBSD `/var/db/imagenext`,
  `/usr/local/etc`; services systemd / rc.d / Windows service). FreeBSD follows the apache24 port: packages ship rc.d
  scripts enabled with `sysrc imagenext_watch_enable=YES`, user `www`, `daemon(8)`, logs in `/var/log` via newsyslog,
  `ap24-mod_imagenext` with `modules.d/280_mod_imagenext.conf`; run inside the web server's jail. Linux packages ship the
  systemd unit (disabled); `service install` is for archives and Windows. **macOS is for development and testing**
  (Homebrew tap, foreground only, no launchd, no modules, no homebrew-core goal). Watch on FreeBSD watches directories
  only (kqueue) and defaults `inventory` to `"1h"`.
- **Packages come from pkg.imagenext.net** (static apt / dnf repositories, archives, `install.sh` / `install.ps1`,
  signed with `imagenext.asc`), plus winget, Chocolatey and Scoop on Windows. Every form's "Getting started" links to
  `guide/install` for adding the repository instead of repeating it. Binaries go to `/usr/bin`; archives and Windows
  register services with `service install` (packages ship the unit / rc.d script). Never point docs at bin.ideamans.com or GitHub-only downloads.
- `docs/.vitepress/structure.ts` is the single source of the nav, the sidebars (a form's sidebar holds its
  copies of the common documents, grouped by `COPY_GROUPS`) and the page list. A page exists in both locales; the build fails if one
  is missing. Form pages get the form's name in `<title>` (`transformPageData` in config.ts).
- Frontmatter values with `: ` must be quoted (YAML).
- Write English first, then the Japanese translation (formal, industry-standard terms). Japanese terms:
  original = オリジナル, variant = 次世代版 (not 原本 / 派生). Also: small site = 小規模サイト (not スモールサイト), the six forms = 形態
  (not プロダクト / 製品), next-generation formats = 次世代画像フォーマット (not 次世代の形式 / 次世代フォーマット), the old
  ones = 従来のフォーマット, watch = 監視サービス (not 常時監視), browser = ブラウザ (not ブラウザー). The tagline: すべての小規模サイトを次世代画像に. The beginner intros and the
  figures say WebP 版 / JPEG 版 (WebP version / the JPEG) and introduce the terms there.
- `cd docs && bun install && bun run build` (dead links fail the build). `bun run preview` (sirv) only
  serves files that existed when it started: restart it after a build that added diagrams.
- **Each form's overview opens for beginners**: a plain-language intro (what the web server already does, what
  image/next adds), then "How it fits together" (ja: 構成): **one component diagram** (two for the server: local and
  proxy) showing which components exist and what data flows between them, with numbered arrows (①…) explained by a
  numbered list under it. Not a sequence: the order of a request in detail is the D2 sequence diagram further down
  ("The flow in detail"). The diagrams are drawn with the flat-animation skill (`~/.claude/skills/flat-animation`):
  `docs/public/animations/src/common.js` (boxes, stores, groups, arrows) and `src/map.js` (every form, both languages;
  the wrapper's `data-work` picks one). `cd docs && bun scripts/animations.mjs [work]` writes the wrappers and the
  still into `docs/public/figures/<lang>/<work>/<scene>-01.webp` (commit them). Text at least 22 px; no numbers that
  were not measured; image/next parts get the thick blue border. Icons are Streamline (CC BY 4.0): keep the credit line.
- **Each form's overview has an *Install* section** after *Requirements*: that form's package commands (copied from
  its *Getting started*; PHP: the zip) and a link to *Getting started*, so a reader landing on the overview has a
  command to copy and a next page. *Choosing a form* opens with a tip to try `imagenext-batch` (install script +
  `run --root`). Keep the commands equal to *Getting started* when either changes.
- **Other diagrams are D2**, written inline as ```d2 fences (the rest of the info string is the alt text).
  `plugins/d2.ts` renders a light and a dark SVG with the d2 CLI (TALA layout, d2 >= 0.9) into
  `docs/public/diagrams/d2/<hash>-{light,dark}.svg`; commit them, so building needs d2 only when a diagram
  changes. Unused SVGs are pruned at the end of `vitepress build`. Do not set `direction`: TALA then
  balances width and height (ELK / dagre stack layers into very wide or very tall diagrams whose text
  shrinks to unreadable). No ASCII-art diagrams (full-width Japanese breaks their alignment).
  - Conventions: every D2 diagram starts with the `inx` class (`stroke-width: 3; bold`) and marks image/next
    parts with `{class: inx}`; a caption under it says "Thick borders: image/next". Use the same node
    names everywhere (Browser, Web server, Originals `<root>`, Variants, Records).
  - Long yes/no chains: a grid with `grid-rows` written **before** `grid-columns` (the first one set is
    the fill direction), questions left, answers right (see guide/choose-a-form).
  - Rows of left-to-right flows to compare: ```` ```d2 layout=elk ... ```` with `grid-rows` and
    `direction: right` **inside each row container** (the root direction does not reach grid cells).
  - **How a form fits a site** (guide/choose-a-form): a relationship chart with TALA, not a sequence. Two
    browsers (`shape: person`, accepting / not accepting WebP), the web server, the directories as containers
    holding files (`shape: page`) and records (`shape: cylinder`), and the converter; labels say who gets what.
  - **Flows over time** (first request, conversion, next request): `shape: sequence_diagram` with numbered
    groups, as in guide/choose-a-form and each form's overview ("The flow"). Set text to 24 px
    (`**.style.font-size: 24` and the two connection globs) and keep to about five participants; group
    originals, variants and records into one "Disk" participant. More participants make the diagram so
    wide that its text becomes unreadable.
  - Check `viewBox` of the generated SVG: wider than ~1400 shrinks the text below readable.
- vitepress-daisyui-theme 0.3.4 ignores `search.options.locales[lang].translations`; the Japanese locale
  repeats them under its own `themeConfig.search` until the theme is fixed.

## Core and worker rules


- **The layout is a contract between forms**: `<cache_dir>/<rel>.<webp|avif>`, key = rel path with `/`.
  Config-only nginx / .htaccess setups serve variants by existence alone, so never change it casually; a change
  bumps `settings::LAYOUT_VERSION` (now 3: state moved out of the cache).
- **Only variants and `.none` marks go to `cache_dir`.** `settings`, `effective.toml`, `records/` (LMDB),
  `worker.lock`, `slots/`, PHP's `log/` go to `state_dir`, always `0660` / `2770` (`perms::Perms::state`).
  Scans skip `cache_dir` and `state_dir` when they lie inside `root`.
- **Configuration** (`config.rs`): flat keys, groups only `webp`, `avif`, `log`; `KEYS` is the single list (type,
  owning form) and drives `Input::set` and Apache directive names (`directive_name`). Unknown keys and keys of
  another form are errors; `effective.toml` carries `form = "<form>"` and only `Form::Batch` reads another form's.
  Defaults per form and OS are computed in `Config::from_input` from a `Platform`; tests use `Platform::for_os`.
  Writing and re-reading `effective.toml` must give an equal `Config` (`effective::tests`).
- **`<state_dir>/settings`** holds layout, conversion hash and `cache_dir`: another `cache_dir` is
  `Error::StateMismatch` (`state.mismatch`, exit 2), an unknown layout `Error::CacheLayout` (`cache.layout`: serve
  originals, convert nothing); only `reset` (which accepts an unknown layout) leads to a new one. `Error::exit_code`
  and `Error::event` map errors for the CLIs and logs.
- **Files first** (`decide`): a variant or mark (`<rel>.<fmt>.none`, empty) is current while its mtime equals
  the original's (`FileStat::same_time`; nanoseconds only when both sides have them). The worker sets it on the
  temporary file, with `file_mode` / `group`, before the rename (`perms::write_atomic`; Windows retries the rename,
  `convert.retry`). A record is used only if the original still matches its full fingerprint; no record or a store
  error falls back to the files (not to "original").
- **Deploys rewrite unchanged originals** (checkout times, `rsync -a`, new inodes). With records, `Record::digest` =
  SHA-256 of `conversion_hash` + the original's bytes; same size and digest → `restamp_if_unchanged` sets the variants' /
  marks' times to the original's and updates the record (`convert.unchanged`), no conversion. No digest (older records,
  `records = "off"`) or a missing variant converts as before.
  **A re-stamp never waits for a slot** (#4): `convert_now` re-stamps before `slots::acquire`, the adapters start the
  converter even when every slot is busy if `slots::worth_starting_when_busy` (a variant / mark with another time, no
  `restamp.lock` held), and imagenext-convert / `convert --stdin` then run `Worker::restamp_sweep` (the whole site,
  re-stamps only, under `<state_dir>/restamp.lock`, `restamp.sweep`) whenever the requested original looked rewritten
  (`Worker::met_rewritten`, even if it had to be converted: its own record may lack the digest). Otherwise a page's burst with `jobs = 1` heals one
  image per view and a site that deploys daily serves originals.
- **`Action::Variant` must be checked on open**: adapters compare the `fstat` of the opened variant with
  `original` (`decide::variant_is_current`), or call `Decider::verified`. With records the decision does not
  `stat` the variant, so a deleted or stale one is only caught there.
- **Memory is the site's responsibility**: no extra work to bound or shrink a conversion's memory for huge images (the
  user decided, 2026-12-18). Defaults stay `policy = "webp"` and `jobs = 1`; AVIF is documented as "servers with memory to
  spare, at the site's own risk" (a 49 MP photo: ~1 GB AVIF, ~240 MB WebP).
- **`smallest` keeps the WebP, the AVIF only when smaller**: when both formats are adopted the worker always keeps
  the WebP and keeps the AVIF only if it is smaller than the WebP (a tie keeps the WebP only); otherwise the AVIF
  becomes `Rejected` + a `.none` mark. Rules that only test `-f` and try AVIF first then serve what the Decider
  picks, and WebP-only clients still get WebP. Part of `conversion_hash` (only for `smallest`; bumped when the rule
  changed, so caches built under an older rule are stale).
- **`Action::Variant { convert: true }`** means "send it, and convert after the response too" (short cache): a wanted
  format is not known yet (`smallest` with one format made), or the cache is stale. Adapters must start the
  conversion for variants as for originals (`Action::converts()`). Stale = `Decider::with_stale(..)`, told by
  `settings::StaleWatch` (reads `settings` at most once a second; never per request). Programs that reset a stale
  cache themselves open with `Worker::open_rebuilding` (its `config.stale` does not ask for `imagenext-batch reset`).
- **Locks** (`lock.rs`): files created exclusively with PID, host and a token; a shared heartbeat thread touches
  held locks every minute; stale after 5 minutes, more than 5 minutes in the future (clock set back), or a dead PID on
  this host (`lock.stale`). `lock::Host` (name, PID, liveness) and `perms::Accounts` (users, groups, root) are
  injectable (`try_lock_on`, `slots::acquire_on`, `prepare_site_with`); tests use fakes instead of real processes and users. `worker.lock` is held by
  `batch` and for the whole life of imagenext-watch (`lock_site` + `batch_locked`); `Error::Locked` = exit 3.
  Tests inject `now` instead of sleeping.
- **An image that kills its process is given up** (`core::attempts`): the worker counts a conversion in `<state_dir>/attempts/` before the
  encoders run and removes the count when it ends; after 3 deaths with the same digest it records `Failed` + `.none`. Keep
  every encoder call inside that guard.
- **`min_free`**: `disk::DiskGuard` (`check` before each image, `tick` every 100 requests); transitions log
  `disk.low` / `disk.ok` once. `Converted::DiskLow` / `Summary::disk_low`.
- **Logging** (`log.rs`): events and fields of `reference/logging.md` (`log::events`), text or JSON Lines, rotation
  of `log.file`, identical warn/error events with an `error` field folded per minute. Text lines escape control
  characters (`escape_controls`): paths come from requests, a raw newline would forge a line (PHP: `inx_log_clean`). The worker logs through the
  `Logger` given to `Worker::open_with_log`.
- **LMDB pitfalls (learned the hard way):** a database handle opened in a read transaction must be
  `commit()`ed, or readers in other processes fail with EINVAL later. Open the env once per process,
  after `fork()`. Readers open read-only and need write access to `lock.mdb`. Keep
  `tests/multiprocess.rs` (several reader processes while the worker writes and grows the map) green.
- `decide` falls back to the files on store errors; adapters must log `decide_reporting`'s error (`store.error`).
- `reset` takes `worker.lock`, then removes only `*.<image ext>.webp|avif` and their `.none` marks under
  `cache_dir` and `settings` + `records/` under `state_dir`. The config refuses a `cache_dir` or `state_dir` equal to
  or above the root, and the two inside each other.
- Unix-only code is `#[cfg(unix)]` (chmod/chown, statvfs, getpwnam, kill); Windows ignores modes and groups.
  Type-check other targets with a stub C compiler (`CC_<target>`/`AR_<target>`), since `cargo check` builds LMDB.

## Tests

Three levels (plan: `../docs/test-plan.md`): **unit** (domain logic with fake `Stat` / `MetaRead` / clock,
a decision table whose rows match the docs' tables, proptest invariants), **integration** (one set of
scenarios in data, run against every form through adapters, and again with records `auto` / `off` / broken:
responses must be the same), **e2e** (packages + real browsers on real use cases, nightly). Never `sleep` in
tests: inject the clock.

```sh
git submodule update --init --recursive
cargo test --release -p imagenext-codec
# Equivalence report against the real target (modernimage-lite built with WITH_AVIF=1):
INX_REF_MODERNIMAGE=/path/to/modernimage-lite cargo test --release -p imagenext-codec --test equivalence -- --nocapture
```

- **Integration: `tests/integration`** (`run.py`, scenarios in `scenarios/*.toml`, adapters in `driver/forms.py`; how to
  run, the CI jobs and the platform gaps: `CONTRIBUTING.md`). A behavior change that a browser can see needs a scenario
  or an `[step.on.<tag>]` override with the reason; keep the gaps table in CONTRIBUTING.md current.
- **The forms outside the workspace have unit tests that need no web server**; keep their glue thin and put
  decisions where these reach them:
  - nginx: `src/logic.rs` (eligibility, headers, outcomes, block settings, slots, respawn hold-back) and
    `src/spawn.rs` (double fork, run for real) take no `ngx` types; `modules/nginx/tests-logic` includes both with
    `#[path]` (`cargo test --manifest-path modules/nginx/tests-logic/Cargo.toml`). The module crate itself only
    builds inside nginx's build (`build.sh <distro>`), so its own `cargo test` does not run elsewhere.
  - Apache: `mod_imagenext.c` decides nothing. Which requests are ours (`inx_request_eligible` from `request_rec`
    fields), extensions, `On|Off` merging, where settings may appear, directive lookup, values, the decision and the
    response headers (`inx_decision_header`) are imagenext-ffi functions tested in
    `crates/imagenext-ffi/src/tests.rs` (also NULL / non-UTF-8 inputs, threads). Keep it so: new logic goes into
    imagenext-ffi, C only copies values in and out. `inx_spawn.h` (double fork) stays C (async-signal-safe);
    `make -C modules/apache test FFI_LIB=<libimagenext_ffi.a>` runs it and `tests/test_ffi.c`, which checks
    `include/imagenext.h` against the Rust ABI.
  - PHP: `php/tests/unit.sh` (docker, PHP 7.4 and 8.3) runs `php/tests/unit.php` with `INX_TEST` defined, so
    `imagenext.php` does not run `inx_main()`; time is `$GLOBALS['inx_now']` (`inx_now()`), program starts are
    `$GLOBALS['inx_exec']` (`inx_exec_hook()`), whole requests run in a child (`tests/request.php`). `inx_send_plan()`
    holds the HTTP logic of `inx_send()` (304, ranges, `If-Range`). `php/tests/run.sh` stays the end-to-end test.
  - `imagenext-convert`: `parse_args` and `run` are tested in `src/tests.rs` (exit codes, slots, stale reset, lock).
- **Seams in the Rust forms** (real implementation by default; tests pass fakes): worker `Encoder` (`Worker::with_encoder`),
  watch `EventSource` / `Watching` (`serve::run_with`) and `Pending` (time as a parameter), server `service::System` /
  `service::Host` (`service::execute_with`), cli `system::run_with` (the `Proceed?` answer). Use them instead of real
  processes, notifications or service managers.
- Reference tools are found on PATH or via `INX_REF_*`; `none` disables one. CI disables the
  distro's cwebp/avifenc because their versions differ from the bundled libraries.
- Acceptance thresholds are constants at the top of `tests/equivalence.rs`, with the measured
  worst cases written next to them. Do not loosen them without recording why.
- `tests/robustness.rs` must never panic or hang on mutated input.
- `tests/variations.rs` synthesizes its inputs; CMYK + ICC cases use the macOS Generic CMYK profile
  and are skipped elsewhere. Each color row has a negative control (profile ignored) that must stay
  clearly above the pass threshold.
