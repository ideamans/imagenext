---
title: How it works
description: Originals, variants, adoption, the serve decision and converting after the response, the pieces every image/next form shares.
---

# How it works

Every form of image/next is built from the same four pieces.

```d2 How the pieces of image/next fit together
request: Request {shape: oval}
decision: "Serve decision\n(module, daemon, PHP or config rules)"
response: "Variant or original" {shape: oval}
worker: "Worker\n(converts after the response,\nor imagenext-batch)"
originals: "Originals\n<root>" {shape: page}
cache: "Cache <cache_dir>" {
  variants: "Variants\nphoto.jpg.webp" {shape: page}
}
state: "State <state_dir>" {
  records: "Records (LMDB,\noptional)" {shape: cylinder}
}
request -> decision
decision -> cache.variants: stat
decision -> state.records: "read\n(when available)"
decision -> response
decision -> worker: "after the response:\nconvert this image"
originals -> worker: read
worker -> cache.variants: write
worker -> state.records: write
```

## Originals and variants

An **original** is an image under your document root (`root`). A **variant** is the same image
in another format, stored in the cache directory (`cache_dir`) at a path derived from the original:

```text
<root>/img/photo.jpg   →   <cache_dir>/img/photo.jpg.webp
                           <cache_dir>/img/photo.jpg.avif
```

The original's extension is kept and the new one appended, so `photo.jpg` and `photo.png` never
collide. Originals are never modified.

Everything that is never served (the records, the conversion settings, locks) lives apart, in the state directory
(`state_dir`), outside the document root by default. See [Cache layout](../reference/cache-layout).

## Adoption

The worker encodes the original in each format the [policy](./policies) asks for, and **adopts** a
variant only if it is at least `min_saving` (5 % by default) smaller than the original. A variant that
is not smaller enough is **rejected**: no file is kept and the original is served. Some inputs are
**unsupported** for a format (an animated GIF cannot become AVIF) and some **fail** (a corrupt file).
With `policy = "smallest"`, when both formats are adopted the WebP is kept and the AVIF only if it is smaller than the WebP (else it is rejected).
Every outcome is kept on disk, so the worker does not try again until the original changes.

## How freshness is kept: files first, records on top {#freshness}

Every form works with the files alone; the record database makes it more precise and faster where it can be
used.

**Files (always written, enough on their own).** The worker gives every variant the original's modification
time. A rejected, unsupported or failed format leaves an empty **mark** instead (`photo.jpg.avif.none`), with
the same time. A variant or mark is fresh while its time **equals** the original's (equal, not newer: an
original replaced by an older file is caught too). This needs only `stat`, so every form can read it.

**Records (LMDB, optional).** The worker also writes a **record** per original in
`<state_dir>/records`: the original's size, modification time in nanoseconds and inode (its
**fingerprint**), the outcome per format and the [notes](../reference/records#notes). Where the records can be
opened, the decision uses them:

| | Files only | With records |
|---|---|---|
| Detects a replaced original | by modification time | by size, time (ns) and inode |
| Work per request | `stat` the original and the variant (or the mark) | `stat` the original, one lookup |
| `status`, `explain`, savings totals | scan the cache | read the records |

Who uses the records: imagenext-server, the modules and `imagenext-batch`, when `records = "auto"` (the
default) and the database can be opened. PHP and the configuration-only forms look at the files.
If the records cannot be opened or fail (permissions, a full reader table, corruption), the decision falls
back to the files: serving goes on, only less precisely.

Two rules keep the files authoritative even when the records are wrong:

- **The files are written first.** The worker writes the variant or mark, then the record. A failed record
  write undoes nothing, so conversion goes on with a broken database.
- **The variant is checked when it is opened.** LMDB has no checksums, so a damaged database may return a wrong
  record instead of an error. When the records say "serve the variant", the variant is opened to be sent
  anyway; if its modification time (`fstat`) does not equal the original's, the original is served instead.
  A wrong record therefore never serves an old variant, at no extra cost.

## The serve decision

For a request, the decision is one of:

| Decision | Response |
|---|---|
| **variant** | the variant, `Content-Type: image/webp` or `image/avif`, `Vary: Accept` |
| **original** | the original, with `Vary: Accept` if another client may get a variant |
| **pass** | not an image image/next handles; served as usual |
| **not found** | 404 |

It takes the client's `Accept` header, a `stat` of the original, and either a `stat` of the variant (or its mark)
or one record lookup. Only explicit `image/avif` and `image/webp` entries count; wildcards such as `*/*` do not.

When the original was never converted, or changed since (no variant or mark, or one with another time), the decision is **original + convert**: the
original is served now, and once the response has been sent, the image is converted. The next request gets
the variant.

Two more cases convert after the response while a variant is served:

- **A format not made yet.** With `policy = "smallest"`, when one format has a current variant and the other has
  neither a variant nor a mark (the policy just changed, or a file was removed by hand), the existing variant is
  sent and the missing format is made after the response.
- **Conversion settings changed** (`config.stale`, see [Settings that require a reset](../reference/configuration#settings-that-require-a-reset)).
  Existing variants are still served, since they are valid images, but none counts as settled: every request asks for
  a conversion. The converter of imagenext-server and of the modules then resets the cache and converts again;
  until it has, originals and old variants are served.

Such a variant gets the short cache, like an original being converted, so clients come back for the result.

## Converting after the response

There is no queue and no daemon to set up. The form that answered the request converts the image itself,
once the response has been sent:

| Form | Converts with |
|---|---|
| imagenext-server | its worker threads |
| PHP | the bundled `imagenext-batch`, started for that image |
| Apache / nginx modules | the bundled converter, started for that image |

At most `jobs` images are converted at the same time per site, and an image already being converted
is normally not converted twice. A request that finds every slot busy converts nothing; a later request for the image tries
again. An image that a deploy only rewrote (same contents, another time) is an exception: its variants just take the
new time, which needs no slot ([deploys](../reference/records#deploys)).

The **worker** is the code that converts. It writes variants atomically and records the outcomes. Besides the
forms above, it runs as `imagenext-watch` (seconds after an original changes) and `imagenext-batch run`, which also remove
variants of originals that disappeared.

## Configuration-only forms

nginx, Apache and IIS can serve variants with configuration alone: "if `<cache_dir><uri>.webp` exists and
the client accepts WebP, serve it". This needs no module, but the web server cannot check freshness or
convert. `imagenext-watch` does both as originals change; `imagenext-batch run` does both when it runs, so run it
after every deploy and on a schedule.
See [Choosing a form](./choose-a-form).
