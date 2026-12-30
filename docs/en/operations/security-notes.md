---
title: Security notes
description: Where image/next is not recommended (large servers, sites where anyone can upload images), what it does not protect against, and what to set before you use it.
---

# Security notes

What image/next does by itself is described in [Security](./security). This page is about the rest: the sites it is
not meant for, and what the site's owner has to take care of.

## Where it is not recommended

::: danger Not recommended
- **Sites where an unspecified number of people can upload images**: social networks, forums, image hosting,
  marketplaces, reviews with photos, and any other site that publishes images from users it does not know.
- **Large servers and large sites**: many sites or many images on one machine, heavy traffic, several servers.
:::

image/next is made for **small sites on one server, whose images are chosen by the people who run the site**. It
converts on the server that serves the site, with that server's memory and CPU.

- **A small file can take a lot of memory to convert.** A file of 1 or 2 MB can legitimately hold 50 million pixels. Converting
  one takes about 2 GB of memory with the default settings. Limits refuse the extreme cases, but no limit tells an
  attacker's image from a large photo. Whoever may upload freely can keep the converter, and with it the site, busy.
- **The original stays public.** image/next adds lighter versions; it does not check, clean or replace what was
  uploaded. It is no substitute for the checks an upload needs.
- **One converter serves the whole site.** With `jobs = 1`, one heavy image delays the others. On a large site that
  is a queue that never empties.

For such sites use an image service or a conversion pipeline separated from the web servers, with its own limits on
memory and time for every image.

The license does not forbid any use. This is a technical recommendation.

## If some of your images come from users

A few known members posting images (staff, authors, a club) is a different matter. Then:

1. **Leave the upload directory out of the conversion**: `exclude = ["uploads/**"]`. Its images are served as they
   are, and nothing on this page about conversion applies to them. This is the simplest and safest setting.
2. If you convert them all the same, **re-encode every image when it is uploaded**, to a size you choose, under a
   name you generate, before it reaches the document root. Many CMSs can do this.
3. Lower `max_pixels` to what your site needs (`max_pixels = 12000000` for 12 megapixels), keep `policy = "webp"` and
   `jobs = 1`, and limit the memory of the service (`MemoryMax=` in a systemd drop-in).

If a conversion ends together with its process three times (a crash, or the system ran out of memory), image/next gives
that image up and serves the original. This stops the repetition, not the first three times.

## Never run PHP where images are

A server that executes `photo.php.jpg` as PHP is open to anyone who can upload a file, with or without image/next:
code can be hidden in a valid image. Give uploads new names, and do not let the web server run scripts in the
directory.

If you switched PHP off for the upload directory only (`uploads/.htaccess`), **do the same for `imagenext/`**. Variants
keep the original's name but live in another directory, which that `.htaccess` does not cover, and a color profile in the
original is copied into them (`icc`).

## What a variant does not hide

- **Metadata.** Variants have no EXIF or XMP, but the original does, and it is still served to anyone who asks for
  it. Remove GPS positions from the original itself.
- **Replaced images.** A variant belongs to an original with the same modification time. If you blur a face or take a
  picture down and the new file keeps the **old time** (`cp -p`, `rsync -t`, a restored backup), the old variant may still
  be served. Run `touch` on the file, or delete its variants. Also purge your CDN.
- **Protected images.** Put directories behind a login or an address restriction in `exclude`
  ([Protected directories](./security#protected-directories)).

## Notes for some forms

- **PHP under PHP-FPM with Apache**: images pass through PHP by default (`'serve' => 'php'`), so visitors who download
  slowly occupy PHP processes, and enough of them stop the pages too. If the number of processes is small, use
  `'serve' => 'direct'` ([Configuration](../php/configuration)), or put a CDN or a buffering proxy in front.
- **Web server**: put nginx, Apache or a CDN in front instead of exposing `imagenext-server` to the internet. It limits
  connections per client and drops clients that read too slowly, but it is not a shield against a flood of requests.
- **Web server, proxy mode**: send it image paths only. It relays nothing but images; what the origin allows the
  proxy's address to read should still not be reachable under an image's name.
- **Run conversions as the web server's user**, not as root.

## Keep it up to date

Turn on your system's [automatic updates](./upgrades#automatic-updates). Fixes for image/next and for the encoders it
includes arrive as new versions. Report vulnerabilities [privately](./security#vulnerabilities).
