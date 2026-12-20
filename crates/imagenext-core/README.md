# imagenext-core

What every image/next form shares, without the codec (so the Apache and nginx modules stay small).

| Module | |
|---|---|
| `config` | the flat settings (`root`, `cache_dir`, `state_dir`, `policy`, …; groups `webp`, `avif`, `log`), `Form` and the per-form / per-OS defaults, `Input::set` for module directives, validation, the conversion hash. Examples: [`examples/`](../../examples) |
| `effective` | `<state_dir>/effective.toml`: the settings in effect, written for the bundled converters and `imagenext-batch` |
| `platform` | per-OS directories (`/var/lib/imagenext`, `/var/db/imagenext`, …) and the site name |
| `duration`, `size` | `"5s"`, `"1h30m"`, bare seconds; `"1GB"`; modes `"0644"` |
| `layout` | original -> variant (`<cache>/<rel>.webp`) and mark (`<rel>.webp.none`) paths, URL / file path validation, proxy query keys |
| `fingerprint` | size + mtime (ns) [+ inode + device]; `same_time` for files, `matches` for records |
| `meta` | the optional LMDB record store (`<state_dir>/records`): one record per original |
| `settings` | `<state_dir>/settings`: layout version, conversion hash and cache directory (`state.mismatch`, `cache.layout`) |
| `accept` | which formats a client accepts (explicit `image/avif` / `image/webp` only) |
| `scope` | which originals are converted (extensions, excludes, hidden, cache and state directories) |
| `decide` | what to send for a request: `Variant` / `Original { convert, vary }` / `Pass` / `NotFound` / `BadPath` |
| `lock`, `slots` | optimistic locks (PID + host, heartbeat every minute, stale after 5 minutes); at most `jobs` conversions at once |
| `perms` | `group` / `file_mode` / `dir_mode`, state `0660` / `2770`, atomic writes (Windows rename retries), free space |
| `disk` | `min_free` (`disk.low` / `disk.ok`) |
| `prepare` | creating a site's directories as root and handing them to the converting user; the batch's fallback state |
| `log` | the shared events, text / JSON Lines, levels, file rotation, identical errors folded per minute |
| `fsinfo` | refuse network file systems |

## The serve decision

```rust
let meta = MetaStore::open_ro(&config).ok().flatten(); // optional: files alone are enough
let d = Decider::new(&config, meta.as_ref(), &Fs);
let (action, store_error) = d.decide_reporting(&rel, accept_header); // log store_error as store.error
match action {
    Action::Variant { path, format, original } => {
        // open `path`; if !variant_is_current(&fstat, &original), treat it as Action::stale_variant()
        /* send as format.content_type(), Vary: Accept */
    }
    Action::Original { convert, vary } => {
        /* send the original; Vary: Accept if `vary`; then, if `convert`, convert this image */
    }
    Action::Pass => { /* not ours */ }
    Action::NotFound | Action::BadPath(_) => { /* 404 / 400 */ }
}
// Cache-Control: config.cache_control(action.cache_class()?) (None by default: no header)
```

Files first, records on top: a variant or mark is current while its modification time equals the
original's. A record, when the store is used, must match the original's full fingerprint; no record or a
store error falls back to the files. A record can be wrong (LMDB has no checksums), so a chosen variant is
checked when it is opened.

## The record store

- Readers open it read-only and never create it; they need write access to `lock.mdb` (LMDB's reader table).
  A reader that cannot open it decides from the files.
- Open it once per process, and after `fork()`.
- When another process grew the map, readers adopt the new size automatically.
- Not on network file systems.
