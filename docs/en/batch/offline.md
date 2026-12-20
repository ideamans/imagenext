---
title: "Converting on another machine"
description: "When the host can run no program at all: convert with imagenext-batch on another machine and upload the variants with the generated .htaccess."
---

# Converting on another machine

If your hosting can run neither PHP programs nor CGI nor cron, image/next cannot convert there. You can
still convert on your own computer and upload the result.

## 1. Mirror the site

```sh
rsync -a you@host:public_html/ ./site/      # -a keeps modification times
```

## 2. Convert locally

```toml
# batch.toml
root = "./site"
cache_dir = "./site/imagenext"
state_dir = "./state"   # records stay here; they are not uploaded
```

```sh
imagenext-batch run --config batch.toml
imagenext-batch gen htaccess --config batch.toml --base / > ./site/.htaccess.imagenext
```

## 3. Upload

Upload `site/imagenext/` (the variants; the records in `./state` stay on your computer) and merge the rules
into the host's `.htaccess`.

## Keeping it fresh

The host serves a variant as long as it exists, so repeat the three steps after changing images. Keep
modification times when copying (`rsync -a`); otherwise every image is converted again.
