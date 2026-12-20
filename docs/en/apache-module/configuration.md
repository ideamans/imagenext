---
title: "Configuration"
description: "The mod_imagenext directives, where each may be written, and which requests the module handles."
---

# Configuration

The Apache module is configured with directives in the server configuration, a virtual host or `.htaccess`. There is
no separate configuration file: Apache's own configuration holds everything.

## Directives

| Directive | Context | |
|---|---|---|
| `ImageNext On\|Off` | server, virtual host, directory, `.htaccess` | Enable or disable the module for these paths. Default **Off**: `LoadModule` alone does nothing. |
| `ImageNextDebugHeader On\|Off` | server, virtual host, `.htaccess` at the document root | Send `X-Imagenext` with the decision. Default Off. |
| `ImageNextRoot <dir>` | server, virtual host | The originals. Default: the virtual host's `DocumentRoot`. |
| `ImageNextCacheDir <dir>` | server, virtual host | Variants and marks. Default: `/var/lib/imagenext/<site>/cache`. |
| `ImageNextStateDir <dir>` | server, virtual host | Records, locks and the `effective.toml` the converter reads. Default: `/var/lib/imagenext/<site>/state`. |
| `ImageNextGroup`, `ImageNextFileMode`, `ImageNextDirMode` | server, virtual host | Group and modes of what the converter writes ([Permissions](../reference/configuration#permissions)). Default: inherited from the parent directory (usually the Apache user's group), `0644`, `0755`. |
| `ImageNextJobs`, `ImageNextAvifThreads`, `ImageNextMaxPixels`, `ImageNextMaxFrames`, `ImageNextMaxSize`, `ImageNextMinFree`, `ImageNextRecords…`, `ImageNextCompareInode`, `ImageNextLog…` | server, virtual host | What the machine can afford (threads, memory, disk), the records and logging. |
| `ImageNext<Setting> <value>` | server, virtual host, `.htaccess` at the document root | Every other setting. |

Every common setting is a directive named `ImageNext` followed by the setting's words in CamelCase:
`policy` → `ImageNextPolicy`, `short_cache` → `ImageNextShortCache`, `webp` → `quality` → `ImageNextWebpQuality`,
`records_max_readers` → `ImageNextRecordsMaxReaders`. Directive names are case-insensitive; lists are separated by
spaces. Every setting, its values and its default: [Configuration](../reference/configuration).

```apache
<VirtualHost *:443>
    ServerName   example.com
    DocumentRoot /var/www/html

    ImageNext            On
    ImageNextPolicy      smallest
    ImageNextExclude     private/** tmp/**
    ImageNextShortCache  5s
    ImageNextLongCache   1d
    ImageNextWebpQuality 80

    <Directory "/var/www/html/downloads">
        ImageNext Off
    </Directory>
</VirtualHost>
```

- **Conversion settings apply to a whole site**: write them in the server configuration, the virtual host, or the
  `.htaccess` at the document root. In a directory or a deeper `.htaccess`, only `ImageNext On|Off` is accepted.
- In `.htaccess`, the directives need `AllowOverride FileInfo` (or `All`) for that directory, like `mod_rewrite`'s.
- **Path directives** (`ImageNextRoot`, `ImageNextCacheDir`, `ImageNextStateDir`) and the permission directives
  (`ImageNextGroup`, `ImageNextFileMode`, `ImageNextDirMode`) are accepted only in the server
  configuration and virtual hosts, never in `.htaccess`. So are the resource directives (`ImageNextJobs`,
  `ImageNextAvifThreads`, `ImageNextMaxPixels`, `ImageNextMaxFrames`, `ImageNextMaxSize`, `ImageNextMinFree`), the
  records (`ImageNextRecords`, `ImageNextRecordsMapSizeMb`, `ImageNextRecordsMaxReaders`, `ImageNextCompareInode`) and
  logging (`ImageNextLog…`): whoever may edit `.htaccess` chooses how the site's images are converted, not how much
  of the server the conversions take.
- `<site>` is the root's path with `/` replaced by `-` (`/var/www/html` → `var-www-html`), so each virtual host gets
  its own directories. The package creates `/var/lib/imagenext`; the
  master process creates the site's directory with root privileges at start-up and hands it to the Apache user.
  See [Defaults per form](../reference/configuration#defaults-per-form) (these are the Linux paths; FreeBSD uses
  `/var/db/imagenext`: [per operating system](../reference/configuration#per-operating-system)).
- The state directory belongs to the site, not to the module: every image/next package on the same site uses the
  same one, so an `imagenext-batch` alongside works under the same locks and records. A state directory records the
  `cache_dir` it belongs to; the module refuses one bound to another cache directory (`state.mismatch` in the error
  log) and says which settings to align.
- Unknown directives and bad values are errors: `apachectl configtest` reports them for the server and virtual host
  configuration. `configtest` does not read `.htaccess`; a mistake there shows as a `500` and in the error log, as
  with any directive.

The module hands the settings to the shared core, which writes them to `<state_dir>/effective.toml` at start-up, on every reload and, when they
changed, before starting the converter. The bundled converter (`/usr/libexec/imagenext/apache/imagenext-convert`) reads that file, and so can
[imagenext-batch](./operations#with-imagenext-batch). See
[How the settings reach the converter](../reference/configuration#how-the-settings-reach-the-converter).

## Which requests it handles

The module touches only image requests. A request is handled when all of these hold:

- the path ends in one of `extensions` (default `jpg`, `jpeg`, `png`, `gif`; case-insensitive; the query string is
  ignored),
- the method is `GET` or `HEAD`,
- Apache serves it as a static file: it is not handed to PHP, a proxy (`mod_proxy`), FastCGI or CGI.

An `Action` of mod_actions keyed on a content type (`Action image/jpeg /cgi-bin/watermark.cgi`) is not seen as a
handler: the module serves the variant and the action does not run. Turn the module off where such actions apply
(`ImageNext Off` in that `<Directory>` / `<Location>`), or put those paths in `exclude`.

Every other request passes after one comparison of its extension: no `stat`, no added headers. For a handled
request, the decision only `stat`s files and, where records are used, reads one; it adds no measurable latency.

## Records and Apache processes

`records_max_readers` (`ImageNextRecordsMaxReaders`, default `1022`) must be at least the number of Apache
processes that read at the same time; otherwise the extra processes decide from the files alone, which is correct
but slower. See [Records](../reference/configuration#records).

## The decision in the access log

`%{IMAGENEXT}e` holds `variant-webp`, `variant-avif`, `original`, `original-converting` or `pass`:

```apache
LogFormat "%h \"%r\" %>s %b imagenext=%{IMAGENEXT}e" imagenext
```
