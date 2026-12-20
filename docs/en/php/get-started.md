---
title: "Getting started"
description: "Upload imagenext-php, set it up from the browser, add the .htaccess rules and convert existing images."
---

# Getting started

## 1. Upload

Download `imagenext-php_<version>.zip` from `https://pkg.imagenext.net/download/imagenext-php/latest/`
([Installation](../guide/install#archives)), extract it and upload the `imagenext/` folder into the document root:

```text
/public_html/
├── .htaccess
└── imagenext/
    ├── imagenext.php
    ├── config.php               ← settings (a PHP array)
    ├── .htaccess                ← allows only imagenext.php and the variants
    ├── bin/                     ← the bundled converter, one per platform
    │   ├── linux-amd64/imagenext-batch
    │   ├── linux-arm64/imagenext-batch
    │   └── freebsd-amd64/imagenext-batch
    ├── cache/                   ← variants (created on first use)
    └── .state/                  ← records, locks and the log (created on first use)
```

- Upload `imagenext/.htaccess` too: some FTP clients hide files whose names start with a dot.
- Upload `bin/` in binary mode. If the FTP client drops the executable permission, `imagenext.php` sets it back
  (`0755`) when the host allows it; the setup page says so when it cannot.
- `imagenext.php` picks the binary for the host (Linux x86_64 or aarch64, FreeBSD amd64). The others are not used;
  you may leave them out.

## 2. Set the admin token

The setup and status pages need a token. Open `https://example.com/imagenext/imagenext.php?setup`: while
`config.php` has no token, the page shows a new token and the line for `config.php`. (`imagenext-batch gen admin-token`
prints the same, if you have `imagenext-batch` on a computer or the host's shell.)

Keep the token (you enter it on the setup page), put the line in `imagenext/config.php` in place of the empty
`admin_token_sha256`, and upload `config.php` again:

```php
<?php
return [
    'admin_token_sha256' => 'b52a...04',
    'policy'             => 'webp',
];
```

The root is the directory above `imagenext/`, and variants go to `imagenext/cache/`, so nothing else is required.
Other settings: [Configuration](./configuration).

## 3. Check the host

Reload `https://example.com/imagenext/imagenext.php?setup` and enter the token. It reports what the host
allows (running the bundled binary, starting programs from PHP, `open_basedir`, free space) and shows the
`.htaccess` block for your paths, and the cron line.

## 4. Add the rules

Paste the block **at the top** of `/public_html/.htaccess`, before a CMS's rules (create the file if there is
none). Reload the setup page: it says whether it finds the block in place and up to date, or below other rules.
Generate it again after changing `serve`, `policy`, `extensions`, `exclude`, `cache_dir`, `short_cache` or
`long_cache`.

The block hands every image request to `imagenext.php`, which sends the current variant or the original. On a host
with a low limit of concurrent PHP processes, choose `'serve' => 'direct'` first: Apache then sends existing variants
itself ([Serving: php or direct](./configuration#serve)).

## 5. Convert existing images

From the setup page, *Convert now* runs the batch in short slices until everything is converted.

## 6. Verify

*Test* on the setup page fetches a converted image from your browser and checks that `config.php` and `.state/`
are not served. Or:

```sh
curl -sI -H 'Accept: image/webp' https://example.com/img/photo.jpg | grep -i -E 'content-type|vary'
```

New images are converted on their first request from then on.

## 7. Add the cron line (optional)

An image replaced under the same name needs nothing: its next request finds the variant older than the original and
converts it again. A cron line converts the images nobody has requested yet and removes the variants of deleted
originals. Almost every shared host offers cron in its control panel; add the line the setup page shows. It uses
absolute paths (cron starts in your home directory, not in the document root), with the platform of your host:

```sh
*/15 * * * * /home/you/public_html/imagenext/bin/linux-amd64/imagenext-batch run --quiet --max-time 50s --config /home/you/public_html/imagenext/.state/effective.toml
```

`effective.toml` is the file `imagenext.php` writes from `config.php`; it exists once the setup page has been opened.

::: tip With `'serve' => 'direct'`, cron is needed for replaced images
Then Apache sends a variant as long as it exists (`.htaccess` can test whether a file exists, not whether it is older
than the original), so after you upload a new `photo.jpg` over the old one, browsers that accept WebP keep getting the
old picture until cron, or *Convert now* on the setup page, converts it again.
:::

Next: [Configuration](./configuration).
