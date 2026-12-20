---
title: "CGI and web cron (example)"
description: "An example of running imagenext-batch from your own CGI script, called by a web cron service, on hosts without cron."
---

# CGI and web cron (example)

On hosting with CGI but no cron, a web cron service (cron-job.org, EasyCron, ...) can call a CGI script
every few minutes, and the script runs the batch for a limited time. image/next does not ship this
script: the host's CGI setup varies too much. Below is a small example to adapt.

## The script

```sh
#!/bin/sh
# imagenext.cgi - an EXAMPLE for hosts without cron. Adapt it; it is yours.
# Called by a web cron service with the header "X-Imagenext-Token: <token>".
CONF=/home/you/imagenext/batch.toml
BIN=/home/you/imagenext/bin/imagenext-batch
# printf %s 'the-token' | sha256sum      (FreeBSD: sha256 -q -s 'the-token')
TOKEN_SHA256=b52a0c...04

given=$(printf %s "$HTTP_X_IMAGENEXT_TOKEN" | sha256sum | cut -d' ' -f1)
if [ "$given" != "$TOKEN_SHA256" ]; then
  printf 'Status: 403 Forbidden\r\nContent-Type: text/plain\r\n\r\nforbidden\n'
  exit 0
fi

out=$("$BIN" run --config "$CONF" --max-time 25s --json --quiet 2>>"${CONF%/*}/cgi-error.log")
case $? in
  0) status='200 OK' ;;              # finished
  4) status='202 Accepted' ;;        # stopped at the time limit: call again
  3) status='409 Conflict' ;;        # another run is still going
  *) status='500 Internal Server Error' ;;
esac
printf 'Status: %s\r\nContent-Type: application/json\r\n\r\n%s\n' "$status" "$out"
```

- Upload `imagenext-batch` (static Linux binary) and `batch.toml` **outside** the document root if the
  host allows it; otherwise deny access to them with `.htaccess`.
- Set `state_dir` in `batch.toml` (for example `/home/you/imagenext/state`): you cannot create
  `/var/lib/imagenext/<site>`, and a CGI script may run without `HOME`, so do not rely on the fallback under
  `~/.local/state`.
- Save the script with LF line endings, mode `0755`. Hosts differ: some need it in `cgi-bin`, some need
  `AddHandler cgi-script .cgi` and `Options +ExecCGI`.
- `--max-time 25s` keeps the run under typical CGI timeouts. Exit codes are in [Commands](./cli).

## The token

Only the hash is stored on the server. Prefer sending the token in a request header, which does not end
up in access logs; if the web cron service cannot set headers, read `QUERY_STRING` instead (and accept that
the token appears in access logs).

## The web cron job

Every 5-15 minutes. The first calls convert the existing images in slices (`202`); later calls handle new
and changed images and return in a second.

## The rules

Serve the variants with the generated `.htaccess` rules: [Apache (.htaccess)](../guide/serve-apache).

::: warning Responsibility
The script runs a program on your server on request. Keep the token secret, check it before doing
anything, and keep the binary and the configuration out of reach of the web.
:::
