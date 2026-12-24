---
title: "PHP (shared hosting)"
description: "imagenext-php for shared hosting: .htaccess hands image requests to PHP, which serves the current variant or the original and starts the bundled converter in the background."
---

# PHP (shared hosting)

Apache's `.htaccess` can hand requests to a PHP script: a standard web server feature, the one a CMS uses. `imagenext-php`
puts a small script in front of your images. For each image request it checks whether the WebP version is still as new
as the JPEG and sends the WebP version to browsers that accept it, otherwise the JPEG, which it then converts into a
WebP version. An image you replace under the same name is converted again on its next request.

It is installed by uploading a folder, so it suits rental hosting where packages and daemons are not allowed.
AVIF versions work the same way ([Conversion policies](../guide/policies)). This manual calls WebP and AVIF versions
**variants**, and the images you uploaded **originals**.

## How it fits together

![How the PHP form fits together](/figures/en/php/1-01.webp)

1. The browser requests an image.
2. Through the `.htaccess` rules, Apache hands every image request to `imagenext.php`.
3. `imagenext.php` compares the modification times of the original and the WebP version and reads one of them: the
   WebP version when it is current and the browser accepts WebP, otherwise the JPEG.
4. It returns the WebP or the JPEG through Apache.
5. When the WebP version is missing or older than the original, `imagenext.php` starts the bundled `imagenext-batch`
   for that image after the response is sent.
6. `imagenext-batch` reads the original and writes the WebP version. From the next request on, `imagenext.php` returns it.

`imagenext.php` and `imagenext-batch` come in the one folder you upload.

*Thick blue borders: image/next; the rest is what you already have.*

<a href="/animations/en/php.html" target="_blank" rel="noopener">Watch the animation</a> · <small>Icons: <a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a> (CC BY 4.0)</small>

## Advantages and drawbacks

**Advantages**

- Needs only .htaccess and PHP, so it fits shared hosting
- A new image starts converting on its first request
- An image replaced under the same name is converted again on its next request; no cron is needed for it

**Drawbacks**

- Requires Apache (.htaccess)
- PHP must be allowed to start a program
- Every image request runs PHP: a little slower than a static file, and it counts against the host's limit on
  concurrent PHP processes. Where that limit is low, `'serve' => 'direct'` lets Apache send existing variants
  without PHP, at the price of replaced images ([Configuration](./configuration#serve))

## When to use it

- Shared hosting with Apache, `.htaccess` and PHP.
- Ideally PHP may start programs (`proc_open`); otherwise cron or [your own CGI with a web cron](../batch/cgi) converts.

Conversion starts on the first request for an image, so new uploads are converted without a schedule.

## Requirements

| | |
|---|---|
| Apache | `mod_rewrite`, `AllowOverride FileInfo` |
| PHP | 7.4 or later (tested on 7.4 and 8.3) |
| Linux x86_64 / aarch64, FreeBSD amd64 | where uploaded binaries may run (the zip bundles one per platform; `imagenext.php` picks the host's) |

## Install

Download `imagenext-php_<version>.zip` from <https://pkg.imagenext.net/download/imagenext-php/latest/>, unzip it and
upload the `imagenext/` folder to the document root. Setting the admin token and adding the `.htaccess` rules:
[Getting started](./get-started).

## The flow in detail

Every image request reaches PHP, which compares times, sends the variant or the original, and converts when needed.

```d2 The PHP flow: the first request starts a conversion, later requests get the variant from imagenext.php
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "Browser"
w: "Apache\n(.htaccess)"
p: "imagenext.php" {class: inx}
x: "imagenext-batch\n(bundled)" {class: inx}
d: "Disk\n(originals, variants)"

"1. The first request": {
  b -> w: "GET /img/a.jpg"
  w -> p: "hand over"
  p -> d: "a.jpg.webp as new\nas a.jpg?"
  d -> p: "no"
  p -> b: "200 JPEG (original)"
  p -> x: "after the response:\nconvert a.jpg"
}
"2. Conversion": {
  x -> d: "read the original"
  x -> x: "convert"
  x -> d: "write a.jpg.webp"
}
"3. The next request": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> p: "hand over"
  p -> d: "a.jpg.webp as new\nas a.jpg?"
  d -> p: "yes"
  p -> b: "200 WebP"
}
```

*Thick borders: image/next. The rest is what you already have.* *Click a diagram to open it at full size.*

## Processing details

1. `.htaccess` hands `GET` / `HEAD` requests for existing images to `imagenext.php`. Excluded paths and names with a
   dot segment are not handed over: Apache serves them as before. Access rules of a directory (`Require`, Basic
   authentication) are checked before the hand-over, so a protected image stays protected.
2. `imagenext.php` `stat`s the original and the variant (or its mark): a variant is current while its modification time
   equals the original's. It sends the current variant the client accepts, or else the original, with `Vary: Accept`,
   `ETag`, `Last-Modified`, `304` and ranges as Apache would, and the short cache (when `short_cache` is set) while a
   conversion is pending.
3. Once the response is sent, `imagenext.php` starts the bundled `imagenext-batch convert` for that image (at most
   `jobs` at a time): for a new image, and for one replaced under the same name. The image's path, which comes from
   the request, is passed on the converter's standard input, never on its command line.
4. *Convert now* on the setup page, or cron, runs `imagenext-batch run`: it converts every image without waiting for a
   request, and removes the variants of deleted originals.

With `'serve' => 'direct'`, `.htaccess` sends existing variants itself and only the rest reaches PHP; a replaced
original then keeps its old variant until *Convert now* or cron converts it again ([Configuration](./configuration#serve)).

PHP never decodes or encodes images; the bundled binary does. Shared details:
[How it works](../guide/how-it-works).

Next: [Getting started](./get-started).
