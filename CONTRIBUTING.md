# Contributing

Thank you for your interest in image/next.

## Contributor License Agreement

Every contribution needs a signed Contributor License Agreement (CLA) before it can be merged:
the individual CLA if you contribute on your own behalf, the corporate CLA if you contribute as
part of your job. The CLA lets ideamans Inc. distribute your contribution under the project's
license and under other licenses in the future; you keep the copyright to your work.

The CLA text and the signing bot are being prepared. Until they are in place, please open an
issue before sending a pull request.

## Issues and pull requests

- **Bugs and feature requests** are GitHub issues (the templates ask for the form, the version and the environment).
  Technical questions are not answered in issues; paid support is described in the documentation.
- **Security problems** are reported privately: see [SECURITY.md](SECURITY.md).
- One pull request per issue, from a branch, closing it (`Closes #123`). Pull requests are squash-merged once CI
  passes. A change ships with its tests, the documentation in both languages and an entry under *Unreleased* in
  [CHANGELOG.md](CHANGELOG.md).
- Every package is released together at one version, following Semantic Versioning: fixes make a patch release,
  new features or settings a minor release. A release is tagged `v<version>` and has GitHub release notes taken from
  the changelog (`packaging/release/README.md`).

## Development

```sh
git submodule update --init --recursive
cargo test --release
# The forms outside the workspace (no web server needed):
cargo test --manifest-path modules/nginx/tests-logic/Cargo.toml   # nginx module logic and spawn
cargo build -p imagenext-ffi && make -C modules/apache test FFI_LIB=../../target/debug/libimagenext_ffi.a
php/tests/unit.sh                                                  # imagenext.php on PHP 7.4 and 8.3 (docker)
```

## Integration tests

`tests/integration` runs every form as an application (real files, processes and web servers) and checks what a
browser gets. One catalogue of scenarios (`scenarios/*.toml`) is run against every form available on the machine
through adapters (`driver/forms.py`), and each scenario three times: records `auto`, `off` and broken (garbage LMDB
files). The responses of the three runs must be the same. Python 3.11+, standard library only.

```sh
cargo build --release -p imagenext-batch -p imagenext-watch -p imagenext-server -p imagenext-convert
python3 tests/integration/run.py --list                       # scenarios, and which forms this machine has
python3 tests/integration/run.py --bins target/release        # every available form
python3 tests/integration/run.py --bins target/release --forms server-local --scenario 'replace-*' --records auto
# Linux: every form, both modules built against the distribution's own Apache and nginx, in a container
tests/integration/ci/build-static.sh target/it-bins           # static musl programs, as released
tests/integration/ci/linux.sh debian13 target/it-bins         # debian12/13, ubuntu2204/2404, alma8/9/10, al2023
```

Forms: `batch-nginx`, `batch-apache`, `batch-iis`, `watch-nginx`, `watch-apache`, `watch-iis` (each with the rules
`gen` writes), `server-local`, `server-proxy` (with a scripted origin), `apache-module`, `nginx-module`, `php-fpm`,
`php-mod`. A scenario is a site (files from `fixtures/`) and steps: `request` + `expect` (status, `type` =
original / webp / avif compared byte for byte with the file, `vary`, `cache` = short / long / none, headers),
`settle` (until the form has converted; batch runs `run`), `put` / `delete` (with `mtime` same / +N / -N),
`configure`, `restart`, `edit_state`, `files`, `wait_log`, `kill_holder`, `concurrent`, `refused`. Where a form
behaves differently by design, the step says so with `[step.on.<tag>]` (tags: the form, its family `batch` /
`watch` / `server` / `module` / `php`, `rules` / `dynamic`, the web server of the rules `nginx` / `apache` / `iis`, `records-<mode>`, the OS) and a comment why; `only` /
`skip` select forms. No sleeps: the driver polls with timeouts (`INX_IT_TIMEOUT`, default 90 s).

### CI

`.github/workflows/ci.yml`: `unit` (fmt, clippy, `cargo test`, nginx logic, Apache C tests, PHP unit), `static`
(musl programs per architecture), `linux` (one container per distribution and architecture: installs Apache, nginx,
PHP-FPM, mod_php, builds both modules, runs every form), `macos`, `windows` (IIS with URL Rewrite), `freebsd` (VM).
Pull requests run unit + Debian 13 and AlmaLinux 9 on amd64; pushes to `main` and *Run workflow* run everything.
The private repository is billed per minute with multipliers (Linux 1x, Windows 2x, macOS 10x).

### Keeping the runs deterministic

Rare failures were each traced to the harness, not to image/next. Keep these in place:

- **Ports are never handed out twice** (`plat.free_port`, continued across runs in a temp file). Ports from
  `bind(0)` were reused while a form restarted, and requests reached another scenario's site.
- **IIS sites get an explicit id** (`/id:<port>`): IIS keeps caches and URL mappings of a deleted site's id for a
  moment, and `appcmd` reuses the lowest free id.
- **`settle` waits for `<state_dir>/slots` to be empty**: the bundled converters write the record after the files,
  and a step right after `settle` must not decide from the files alone.
- **Windows stops the server with Ctrl+Break** (`web.Proc.stop`), not `TerminateProcess`, and the server installs its
  handlers before the port opens, so conversions in progress finish (as on `SIGTERM`).
- IIS sometimes answers `500` while `applicationHost.config` reloads: `web.request` retries.

A new rare failure: read the response headers in the log (size, `Last-Modified`) before blaming timing.

### Platform gaps

What CI does not run, and why. Add to this table rather than skipping silently.

| Gap | Why | Covered elsewhere |
|---|---|---|
| SELinux enforcing | containers run without it | `getting-started-test` (packages on real VMs) |
| macOS: modules, PHP | macOS is for development (no modules); no PHP on the runner | Linux |
| Windows: modules, PHP | not built for Windows | - |
| Windows: `cargo test` | about 120 unit tests assume Unix paths (absolute `/…` paths, Windows paths written into TOML basic strings) | the integration tests run every Windows form |
| FreeBSD: PHP | not set up in the VM | Linux |
| `php-mod` only where the distribution packages mod_php | Debian, Ubuntu, AlmaLinux 8 (PHP 7.4, the oldest supported) | `php-fpm` everywhere |
| IIS: `+` in a path, `If-None-Match` | IIS refuses `+` by default (`allowDoubleEscaping`); `gen iis` drops ETags on images | marked per scenario |
| A cache layout changed under a running server, watch or module | they read `settings` but do not stop on an unknown layout until restarted; the scenario restarts | known bug |
| PHP on an unknown layout keeps serving existing variants | `imagenext.php` reads the state only when it would convert | by design (no extra read per request) |
| IIS: the default `serverRuntime` | IIS caches lookups of frequently requested images; the main run uses the setting `guide/serve-iis` recommends, a second run keeps the default and skips the steps tagged `iis-hitcache` | - |
| Packages, systemd units, rc.d scripts, `service install` | the integration tests run the programs from the build | `getting-started-test` |

English is the project language for code, comments, issues and pull requests.
