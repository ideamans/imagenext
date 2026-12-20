# imagenext-worker

Turns originals into adopted WebP / AVIF variants (with [imagenext-codec](../imagenext-codec)) and keeps
the cache consistent with the source tree.

| | |
|---|---|
| `Worker::open_with_log(config, logger)` | checks `<state_dir>/settings` (`state.mismatch`, `cache.layout`, `config.stale`), creates the directories with their modes, opens the record store when `records = "auto"`; when it cannot, goes on with files only (`records_unavailable()`, `store.error`) |
| `Worker::convert(rel)` | converts one original unless it is fresh; `DiskLow` below `min_free` |
| `Worker::convert_now(rel)` | the conversion after a response: takes one of `jobs` slots, `Busy` / `AlreadyConverting` / `DiskLow` otherwise |
| `Worker::batch(opts)` | under the site's `worker.lock` (`Error::Locked`, exit code 3): walks the root (no directory symlinks), converts what needs it, then prunes what belongs to originals that are gone |
| `lock_site` + `Worker::batch_locked` | for imagenext-watch, which holds `worker.lock` while it runs |
| `RunOptions::max_duration` | stops starting conversions after a time (`--max-time`); `Summary::incomplete` says to run again (exit code 4) |
| `reset_plan(config)`, `reset(config, log)` | removes variants (`*.<ext>.webp|avif`) and marks (`.none`) under `cache_dir`, settings and records under `state_dir`, and nothing else |
| `stats(config, meta)` | counts and savings for `status` |

Per original and per wanted format: encode, adopt if at least `min_saving` smaller than the original;
otherwise `Rejected`, `Unsupported` (GIF to AVIF, HDR PNG, 4:1:1 JPEG, ...) or `Failed`. Each format leaves
a file with the original's modification time: the variant, or an empty mark. Files are written atomically,
only if the original did not change during the conversion, and before the record; a failed record write
undoes nothing. A symlink that resolves outside the root is never converted. One batch runs at a time
(`<state_dir>/worker.lock`). Variants get `file_mode` / `group` before the rename.
