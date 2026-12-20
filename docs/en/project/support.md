---
title: Support policy
description: Which systems and versions image/next is tested on, and what paid support covers.
---

# Support policy

## What the open source project tests

image/next is tested on the **latest stable release** of each supported platform and server:

| | Tested |
|---|---|
| Linux | latest Debian stable, latest Ubuntu LTS, latest AlmaLinux / Rocky Linux |
| BSD | latest FreeBSD release |
| macOS | latest macOS release (arm64): building and running, for development and testing only |
| Windows | latest Windows Server |
| Web servers | latest Apache 2.4, latest nginx stable and mainline, latest IIS |
| PHP | latest release |

Older releases often work but are not tested.

macOS is tested so that image/next builds and runs there for development and trying it locally; it is **not supported
in production** (no service, no modules; see [Per operating system](../reference/configuration#per-operating-system)).

## Distribution

image/next is distributed through each platform's package managers
([Installation](../guide/install#package-managers)): first through channels the project runs and catalogs that accept a
manifest, then, as a goal, through the platforms' own repositories (Debian, Fedora and EPEL, FreeBSD ports). Acceptance there depends on those projects' reviewers, so it has no date. To meet their requirements,
every release:

- publishes a source archive, `<package>-v<version>-src.tar.gz`, with the vendored crates and the codec submodules,
  which builds offline;
- ships the license files, man pages and shell completions;
- is built reproducibly.

Distributions prefer their own libwebp, libavif and aom. A build option links those instead of the bundled copies
(`--features system-codecs`); `version` then prints the system libraries' versions. Output may then differ slightly
from the pinned versions: the numbers on [Quality](../conversion/quality) are measured with the bundled ones.

## Not supported

- Caches on network file systems (NFS, SMB, EFS) and caches shared between servers.
- CDNs that cannot vary on `Accept`. See [CDNs and Vary](../guide/cdn).
- Hosts where no program can be run at all (see [Choosing a form](../guide/choose-a-form)).

## Paid support

ideamans Inc. offers paid support for:

- older operating systems, web servers and PHP versions,
- support in Japanese,
- installation and operation on your servers.

The documentation in English is the reference; the Japanese pages are translations.
