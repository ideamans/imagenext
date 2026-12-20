#!/bin/bash
# End-to-end test of imagenext-php in docker, following the manual as a user would:
# extract the zip, upload imagenext/ (an FTP client that drops the executable bit), open ?setup,
# put the token's hash in config.php, log in, paste the .htaccess block above a WordPress block, convert.
#
#   [SERVE=php|direct] php/tests/run.sh <env> <zip> [port]
#     env: mod83 (php:8.3-apache, mod_php), mod74 (php:7.4-apache), fpm83 (Apache + PHP-FPM as the site's user)
#     SERVE: the `serve` setting written to config.php (default php: every image request goes through imagenext.php)
#
# Needs docker (the image's architecture must match a bundled binary), curl, unzip, python3.
set -u
env=$1
zip=$2
port=${3:-28190}
serve=${SERVE:-php}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
sample=${SAMPLE_SITE:?set SAMPLE_SITE to a directory of sample images (JPEG, PNG, GIF)}
work="$repo/target/php/t/$env-$serve"
name="inx-php-$env-$serve"
url="http://127.0.0.1:$port"
pass=0
fail=0

ok() { echo "  ok   $*"; pass=$((pass + 1)); }
ng() { echo "  FAIL $*"; fail=$((fail + 1)); }
check() { if eval "$2"; then ok "$1"; else ng "$1"; fi; }
hdr() { curl -s -o /dev/null -D - "$@" | tr -d '\r'; }
field() { grep -i "^$1:" | head -1 | cut -d' ' -f2-; }

case $env in
  mod83) image=php:8.3-apache; docroot=/var/www/html; owner=www-data ;;
  mod74) image=php:7.4-apache; docroot=/var/www/html; owner=www-data ;;
  fpm83) image=inx-php-fpm83; docroot=/home/user1/public_html; owner=user1
         docker build -q -t inx-php-fpm83 "$here/fpm" >/dev/null || exit 1 ;;
  *) echo "unknown env $env" >&2; exit 2 ;;
esac

echo "== $env ($image), serve $serve"
rm -rf "$work"; mkdir -p "$work/upload" "$work/site"
# The user extracts the zip on their computer ...
(cd "$work/upload" && unzip -q "$zip")
# ... and uploads the site and imagenext/ with an FTP client that does not keep modes.
cp -R "$sample/." "$work/site/"
cp -R "$work/upload/imagenext" "$work/site/imagenext"
find "$work/site" -type f -exec chmod 0644 {} +
# A WordPress-style .htaccess already in place, and a front controller.
cat > "$work/site/.htaccess" <<'EOF'
# BEGIN WordPress
<IfModule mod_rewrite.c>
RewriteEngine On
RewriteBase /
RewriteRule ^index\.php$ - [L]
RewriteCond %{REQUEST_FILENAME} !-f
RewriteCond %{REQUEST_FILENAME} !-d
RewriteRule . /index.php [L]
</IfModule>
# END WordPress
EOF
echo '<?php echo "WP:" . $_SERVER["REQUEST_URI"];' > "$work/site/index.php"

docker rm -f "$name" >/dev/null 2>&1
docker run -d --name "$name" -p "$port:80" "$image" sh -c \
  'a2enmod rewrite headers >/dev/null 2>&1; sed -i "s/AllowOverride None/AllowOverride All/" /etc/apache2/apache2.conf; if [ -x /usr/local/sbin/php-fpm ]; then php-fpm -D; exec apachectl -D FOREGROUND; else exec apache2-foreground; fi' >/dev/null
docker exec "$name" sh -c "rm -rf $docroot/* $docroot/.htaccess; mkdir -p $docroot"
docker cp "$work/site/." "$name:$docroot/"
docker exec "$name" sh -c "chown -R $owner: $docroot && find $docroot -type d -exec chmod 0755 {} + && find $docroot -type f -exec chmod 0644 {} +"
for i in $(seq 1 30); do curl -s -o /dev/null "$url/" && break; sleep 0.5; done

# --- setup without a token: the page suggests one
page=$(curl -s "$url/imagenext/imagenext.php?setup")
token=$(printf '%s' "$page" | python3 -c 'import sys,re,html; p=sys.stdin.read(); m=re.findall(r"<pre>([^<]*)</pre>", p); print(html.unescape(m[0]) if m else "")')
line=$(printf '%s' "$page" | python3 -c 'import sys,re,html; p=sys.stdin.read(); m=re.search(r"<pre>(\s*&#039;admin_token_sha256&#039;[^<]*)</pre>", p); print(html.unescape(m.group(1)).strip() if m else "")')
check "?setup suggests a token and the config.php line" '[ ${#token} -eq 43 ] && [ -n "$line" ]'
check "an image is served while config.php has no token" '[ "$(hdr "$url/img/brands/plume.png" | head -1)" = "HTTP/1.1 200 OK" ]'

# --- put the line in config.php (as the user edits and uploads it), with the caching settings for a CDN
python3 - "$work/site/imagenext/config.php" "$line" "$serve" <<'EOF'
import sys
p, line, serve = sys.argv[1], sys.argv[2], sys.argv[3]
t = open(p).read().replace("'admin_token_sha256' => '',", line)
t = t.replace("// 'short_cache' => '5s',", "'short_cache' => '5s',").replace("// 'long_cache'  => '1d',", "'long_cache'  => '1d',")
t = t.replace("// 'exclude'     => ['members/**'],", "'exclude'     => ['img/anim/**'],")
if serve != 'php':
    t = t.replace("// 'serve'       => 'php',", "'serve'       => '%s'," % serve)
open(p, 'w').write(t)
EOF
docker cp "$work/site/imagenext/config.php" "$name:$docroot/imagenext/config.php"
docker exec "$name" chown "$owner" "$docroot/imagenext/config.php"

jar="$work/cookies"
code=$(curl -s -o /dev/null -w '%{http_code}' -c "$jar" --data-urlencode "token=wrong" "$url/imagenext/imagenext.php?setup")
check "a wrong token is refused (403)" '[ "$code" = 403 ]'
code=$(curl -s -o /dev/null -w '%{http_code}' -c "$jar" --data-urlencode "token=$token" "$url/imagenext/imagenext.php?setup")
check "login with the token (303)" '[ "$code" = 303 ]'
page=$(curl -s -b "$jar" "$url/imagenext/imagenext.php?setup")
printf '%s' "$page" > "$work/setup.html"
check "setup: config.php read without errors" 'printf "%s" "$page" | grep -q "Read without errors"'
check "setup: the binary runs (chmod restored the executable bit)" 'printf "%s" "$page" | grep -q "imagenext-batch [0-9]"'
check "setup: starting programs is allowed" 'printf "%s" "$page" | grep -q "Allowed (proc_open)"'
check "setup: says the block is not in .htaccess yet" 'printf "%s" "$page" | grep -q "not in that file yet"'
block=$(printf '%s' "$page" | python3 -c 'import sys,re,html; p=sys.stdin.read(); print(html.unescape(re.search(r"<textarea id=\"block\" readonly>(.*?)</textarea>", p, re.S).group(1)), end="")')
csrf=$(printf '%s' "$page" | python3 -c 'import sys,re; print(re.search(r"\"csrf\":\"([0-9a-f]+)\"", sys.stdin.read()).group(1))')
printf '%s' "$block" > "$work/block.htaccess"

# --- before the block: WordPress serves pages, images are plain
check "WordPress page before the block" '[ "$(curl -s "$url/some/page")" = "WP:/some/page" ]'

# --- paste the block at the top of .htaccess
{ printf '%s\n' "$block"; cat "$work/site/.htaccess"; } > "$work/site/.htaccess.new"
docker cp "$work/site/.htaccess.new" "$name:$docroot/.htaccess"
docker exec "$name" chown "$owner" "$docroot/.htaccess"
page=$(curl -s -b "$jar" "$url/imagenext/imagenext.php?setup")
check "setup: the block is in place and up to date" 'printf "%s" "$page" | grep -q "in place and up to date"'
check "WordPress page after the block" '[ "$(curl -s "$url/some/page")" = "WP:/some/page" ]'
check "a missing image still reaches WordPress (404 page)" '[ "$(curl -s "$url/img/missing.jpg")" = "WP:/img/missing.jpg" ]'

A='Accept: image/avif,image/webp,image/apng,*/*;q=0.8'
img=/img/items/89a61c4b-974a-4d98-8f7f-302176be7756.jpg
h=$(hdr -H "$A" "$url$img")
check "first request: the original" '[ "$(echo "$h" | field content-type)" = image/jpeg ]'
check "first request: short cache" '[ "$(echo "$h" | field cache-control)" = "public, max-age=5" ]'
check "first request: Vary: Accept" 'echo "$h" | grep -qi "^vary: .*accept"'
for i in $(seq 1 40); do docker exec "$name" test -f "$docroot/imagenext/cache$img.webp" && break; sleep 0.25; done
check "the variant was written after the response" 'docker exec "$name" test -f "$docroot/imagenext/cache$img.webp"'
h=$(hdr -H "$A" "$url$img")
check "next request: WebP" '[ "$(echo "$h" | field content-type)" = image/webp ]'
check "next request: Vary: Accept" 'echo "$h" | grep -qi "^vary: .*accept"'
check "next request: long cache" '[ "$(echo "$h" | field cache-control)" = "public, max-age=86400" ]'
if [ "$serve" = php ]; then
  check "next request: sent by imagenext.php (X-Powered-By: PHP)" 'echo "$h" | grep -qi "^x-powered-by: php"'
else
  check "next request: sent by Apache (no X-Powered-By)" '! echo "$h" | grep -qi "^x-powered-by:"'
fi
etag=$(echo "$h" | field etag)
h=$(hdr -H "$A" -H "If-None-Match: $etag" "$url$img")
check "next request: If-None-Match of the WebP gets 304 with Vary" 'echo "$h" | head -1 | grep -q " 304" && echo "$h" | grep -qi "^vary: .*accept"'
h=$(hdr -H 'Accept: image/png,image/*;q=0.8,*/*;q=0.5' "$url$img")
check "a client without WebP: the original, Vary, long cache" '[ "$(echo "$h" | field content-type)" = image/jpeg ] && echo "$h" | grep -qi "^vary: .*accept" && [ "$(echo "$h" | field cache-control)" = "public, max-age=86400" ]'
h=$(hdr -H 'Accept: image/webp;q=0, */*' "$url$img")
check "Accept with image/webp;q=0: the original" '[ "$(echo "$h" | field content-type)" = image/jpeg ]'

# A name with a space and an upper-case extension
sp='/img/items/photo%20with%20space.JPG'
curl -s -o /dev/null -H "$A" "$url$sp"
for i in $(seq 1 40); do docker exec "$name" test -f "$docroot/imagenext/cache/img/items/photo with space.JPG.webp" && break; sleep 0.25; done
check "a name with a space is converted and served" '[ "$(hdr -H "$A" "$url$sp" | field content-type)" = image/webp ]'

# Excluded and GIF under webp
h=$(hdr -H "$A" "$url/img/anim/spinner.gif")
check "an excluded image is the original, no Vary" '[ "$(echo "$h" | field content-type)" = image/gif ] && ! echo "$h" | grep -qi "^vary:"'

# --- protection
for p in /imagenext/config.php /imagenext/.state/effective.toml /imagenext/.state/log/imagenext.log /imagenext/.htaccess \
         "/imagenext/cache$img.webp" /imagenext/cache/ /imagenext/bin/linux-arm64/imagenext-batch /imagenext/; do
  c=$(curl -s -o /dev/null -w '%{http_code}' "$url$p")
  check "denied: $p ($c)" '[ "$c" = 404 ] || [ "$c" = 403 ]'
done
c=$(curl -s -o /dev/null -w '%{http_code}' "$url/%69magenext/cache$img.webp")
check "denied: percent-encoded /%69magenext/cache/... ($c)" '[ "$c" = 404 ] || [ "$c" = 403 ]'
c=$(curl -s -o /dev/null -w '%{http_code}' -H "$A" "$url/private/secret.jpg")
check "a protected directory stays protected ($c)" '[ "$c" = 403 ]'
docker exec "$name" sh -c "mkdir -p $docroot/members && cp $docroot/img/brands/plume.png $docroot/members/a.png && printf 'AuthType Basic\nAuthName x\nAuthUserFile /dev/null\nRequire valid-user\n' > $docroot/members/.htaccess && chown -R $owner: $docroot/members"
c=$(curl -s -o /dev/null -w '%{http_code}' -H "$A" "$url/members/a.png")
check "a directory behind Basic authentication stays protected ($c)" '[ "$c" = 401 ]'
c=$(curl -s -o /dev/null -w '%{http_code}' "$url/img/a.jpg?setup")
check "?setup on an image URL is not the setup page ($c)" '[ "$c" = 200 ] || [ "$c" = 404 ]'

# --- Convert now
n=0
while :; do
  n=$((n + 1))
  res=$(curl -s -b "$jar" --data-urlencode "action=run" --data-urlencode "csrf=$csrf" "$url/imagenext/imagenext.php?setup")
  rc=$(printf '%s' "$res" | python3 -c 'import sys,json; print(json.load(sys.stdin)["code"])')
  [ "$rc" = 4 ] && [ $n -lt 50 ] && continue
  [ "$rc" = 3 ] && [ $n -lt 50 ] && { sleep 2; continue; }
  break
done
printf '%s\n' "$res" > "$work/convert-now.json"
check "Convert now finished (exit 0 after $n slice(s))" '[ "$rc" = 0 ]'
check "Convert now converted the PNGs" '[ "$(hdr -H "$A" "$url/img/brands/plume.png" | field content-type)" = image/webp ]'

# --- replace an original under the same name
mt() { docker exec "$name" stat -c %Y "$1" 2>/dev/null; }
before=$(curl -s -H "$A" "$url$img" | shasum | cut -c1-12)
new=$(docker exec "$name" cat "$docroot/img/items/d08e2de2-68ad-469e-99a2-bb4d591f69c2.jpg" | shasum | cut -c1-12)
docker exec "$name" sh -c "cp $docroot/img/items/d08e2de2-68ad-469e-99a2-bb4d591f69c2.jpg $docroot$img && touch -d '2027-01-01 00:00:00' $docroot$img"
if [ "$serve" = php ]; then
  h=$(hdr -H "$A" "$url$img")
  first=$(curl -s -H 'Accept: image/jpeg' "$url$img" | shasum | cut -c1-12)
  check "after replacing an original: the next request gets the new original, short cache (not the old variant)" \
    '[ "$(echo "$h" | field content-type)" = image/jpeg ] && [ "$(echo "$h" | field cache-control)" = "public, max-age=5" ] && [ "$first" = "$new" ]'
  for i in $(seq 1 40); do [ "$(mt "$docroot/imagenext/cache$img.webp")" = "$(mt "$docroot$img")" ] && break; sleep 0.25; done
  after=$(curl -s -H "$A" "$url$img" | shasum | cut -c1-12)
  ct=$(hdr -H "$A" "$url$img" | field content-type)
  check "after replacing an original: converted again after the response, then the new variant ($((i * 250)) ms)" '[ "$after" != "$before" ] && [ "$ct" = image/webp ]'
  old=$(curl -s -H 'Accept: image/png,image/*;q=0.8,*/*;q=0.5' "$url$img" | shasum | cut -c1-12)
  check "after replacing an original: a client without WebP gets the new original" '[ "$old" = "$new" ]'
else
  stale=$(curl -s -H "$A" "$url$img" | shasum | cut -c1-12)
  check "serve direct: after replacing an original, Apache still sends the old variant (known: .htaccess cannot compare times)" '[ "$stale" = "$before" ]'
  curl -s -b "$jar" --data-urlencode "action=run" --data-urlencode "csrf=$csrf" "$url/imagenext/imagenext.php?setup" > /dev/null
  after=$(curl -s -H "$A" "$url$img" | shasum | cut -c1-12)
  ct=$(hdr -H "$A" "$url$img" | field content-type)
  check "serve direct: after Convert now, the new variant" '[ "$after" != "$before" ] && [ "$ct" = image/webp ]'
fi

# --- conditional and range requests: through PHP with serve php (Apache's own with serve direct)
for acc in 'image/png,*/*;q=0.5' 'image/avif,image/webp,*/*;q=0.8'; do
  h=$(hdr -H "Accept: $acc" -r 0-99 "$url$img")
  check "range request ($acc): 206 with Content-Range and Content-Length 100" 'echo "$h" | head -1 | grep -q " 206" && echo "$h" | grep -qi "^content-range: bytes 0-99/" && [ "$(echo "$h" | field content-length)" = 100 ]'
  etag=$(hdr -H "Accept: $acc" "$url$img" | field etag)
  c=$(curl -s -o /dev/null -w '%{http_code}' -H "Accept: $acc" -H "If-None-Match: $etag" "$url$img")
  check "If-None-Match ($acc): 304" '[ "$c" = 304 ]'
  lm=$(hdr -H "Accept: $acc" "$url$img" | field last-modified)
  c=$(curl -s -o /dev/null -w '%{http_code}' -H "Accept: $acc" -H "If-Modified-Since: $lm" "$url$img")
  check "If-Modified-Since ($acc): 304" '[ "$c" = 304 ]'
done
c=$(curl -s -o /dev/null -w '%{http_code}' -I "$url$img")
check "HEAD gets 200" '[ "$c" = 200 ]'
len=$(hdr -H "$A" "$url$img" | field content-length)
got=$(curl -s -H "$A" "$url$img" | wc -c | tr -d ' ')
size=$(docker exec "$name" stat -c %s "$docroot/imagenext/cache$img.webp")
# Under PHP-FPM too: imagenext/.htaccess sets ap_trust_cgilike_cl for imagenext.php (Apache >= 2.4.59 drops it otherwise).
check "the body is the whole variant, with its Content-Length ($got bytes; Content-Length ${len:-none})" '[ "$got" = "$size" ] && [ "$len" = "$got" ]'
hlen=$(curl -s -o /dev/null -D - -I -H "$A" "$url$img" | tr -d '\r' | field content-length)
check "HEAD has the same Content-Length (${hlen:-none})" '[ "$hlen" = "$size" ]'
if [ "$serve" = php ]; then
  c=$(curl -s -o /dev/null -w '%{http_code}' -X POST "$url$img")
  check "POST to an image is not handed to PHP ($c)" '[ "$c" != 200 ] || [ -z "$(hdr -X POST "$url$img" | grep -i "^vary:")" ]'
fi

# --- a syntax error in config.php does not break the site
docker exec "$name" sh -c "cp $docroot/imagenext/config.php /tmp/config.php.ok && printf '<?php return [ oops' > $docroot/imagenext/config.php"
docker exec "$name" sh -c "touch -d '2027-03-03 00:00:00' $docroot/img/brands/novella.png; rm -f $docroot/imagenext/cache/img/brands/novella.png.webp*"
h=$(hdr -H "$A" "$url/img/brands/novella.png")
check "config.php with a syntax error: the original is served" '[ "$(echo "$h" | field content-type)" = image/png ]'
page=$(curl -s -b "$jar" "$url/imagenext/imagenext.php?setup")
check "config.php with a syntax error: ?setup shows the message" 'printf "%s" "$page" | grep -q "class=\"bad\">config.php: "'
docker exec "$name" sh -c "cp /tmp/config.php.ok $docroot/imagenext/config.php"
log=$(docker exec "$name" cat "$docroot/imagenext/.state/log/imagenext.log" 2>/dev/null)
check "the log has config.error and convert.done" 'echo "$log" | grep -q config.error && echo "$log" | grep -q convert.done'

# --- changing the conversion settings rebuilds the cache by itself (config.stale), as watch, server and the modules do
cfg() { # <python replace expression on t>: edit the working copy of config.php and upload it
  python3 - "$work/site/imagenext/config.php" "$1" <<'PY'
import sys
p = sys.argv[1]; t = open(p).read(); t = eval(sys.argv[2]); open(p, 'w').write(t)
PY
  sleep 1 # a new second, as an upload some time later
  docker cp "$work/site/imagenext/config.php" "$name:$docroot/imagenext/config.php"
  docker exec "$name" chown "$owner" "$docroot/imagenext/config.php"
}
count() { docker exec "$name" sh -c "find $docroot/imagenext/cache -name '*.$1' | wc -l" | tr -d ' '; }
webps=$(count webp)
cfg "t.replace(\"'policy' => 'webp',\", \"'policy' => 'avif',\")"
if [ "$serve" = php ]; then
  h=$(hdr -H "$A" "$url$img")
  check "policy webp -> avif: the next request gets the original with the short cache, not the old WebP" \
    '[ "$(echo "$h" | field content-type)" = image/jpeg ] && [ "$(echo "$h" | field cache-control)" = "public, max-age=5" ]'
else
  # Apache sends existing variants without PHP: opening ?status starts the rebuild.
  curl -s -b "$jar" "$url/imagenext/imagenext.php?status" > /dev/null
fi
for i in $(seq 1 120); do
  docker exec "$name" test -f "$docroot/imagenext/.state/rebuild.lock" || { [ "$(count webp)" = 0 ] && [ "$(count avif)" -gt 0 ] && break; }
  sleep 0.5
done
check "policy webp -> avif: the cache was reset and rebuilt in the background ($webps WebP -> $(count webp) WebP, $(count avif) AVIF, $((i / 2)) s)" \
  '[ "$(count webp)" = 0 ] && docker exec "$name" test -f "$docroot/imagenext/cache$img.avif" && ! docker exec "$name" test -f "$docroot/imagenext/.state/rebuild.lock"'
if [ "$serve" = php ]; then
  check "policy webp -> avif: then AVIF without any manual step" '[ "$(hdr -H "$A" "$url$img" | field content-type)" = image/avif ]'
  check "policy webp -> avif: a client without AVIF gets the original" '[ "$(hdr -H "Accept: image/webp,*/*" "$url$img" | field content-type)" = image/jpeg ]'
fi
log=$(docker exec "$name" cat "$docroot/imagenext/.state/log/imagenext.log" 2>/dev/null)
check "the log has config.stale (rebuilding)" 'echo "$log" | grep -q "config.stale.*rebuilding"'
# A setting that does not change conversions: checked once, nothing rebuilt.
avifs=$(count avif)
cfg "t.replace(\"// 'jobs'        => 1,\", \"'jobs'        => 2,\")"
curl -s -o /dev/null -H "$A" "$url/img/brands/plume.png"
for i in $(seq 1 40); do docker exec "$name" test -f "$docroot/imagenext/.state/rebuild.lock" || break; sleep 0.25; done
check "jobs 1 -> 2: the variants stay ($(count avif) AVIF)" '[ "$(count avif)" = "$avifs" ]'
if [ "$serve" = php ]; then
  check "jobs 1 -> 2: variants are served again right after the check" '[ "$(hdr -H "$A" "$url$img" | field content-type)" = image/avif ]'
fi
# background off: requests do not rebuild; Convert now does.
cfg "t.replace(\"'policy' => 'avif',\", \"'policy' => 'webp',\").replace(\"// 'background'  => 'auto',\", \"'background'  => 'off',\")"
curl -s -o /dev/null -H "$A" "$url$img"
sleep 1
check "background off: a request does not rebuild the cache" '[ "$(count avif)" = "$avifs" ] && [ "$(count webp)" = 0 ]'
page=$(curl -s -b "$jar" "$url/imagenext/imagenext.php?setup")
check "background off: ?setup asks for Convert now" 'printf "%s" "$page" | grep -q "click Convert now"'
n=0
while :; do
  n=$((n + 1))
  res=$(curl -s -b "$jar" --data-urlencode "action=run" --data-urlencode "csrf=$csrf" "$url/imagenext/imagenext.php?setup")
  rc=$(printf '%s' "$res" | python3 -c 'import sys,json; print(json.load(sys.stdin)["code"])')
  [ "$rc" = 4 ] && [ $n -lt 50 ] && continue
  [ "$rc" = 3 ] && [ $n -lt 50 ] && { sleep 2; continue; }
  break
done
check "background off: Convert now resets and converts again (exit $rc; $(count webp) WebP, $(count avif) AVIF)" \
  '[ "$rc" = 0 ] && [ "$(count avif)" = 0 ] && [ "$(count webp)" -ge "$webps" ]'
docker exec "$name" sh -c "cp /tmp/config.php.ok $docroot/imagenext/config.php"

# --- ?status
page=$(curl -s -b "$jar" "$url/imagenext/imagenext.php?status")
printf '%s' "$page" > "$work/status.html"
check "?status shows counts and the log" 'printf "%s" "$page" | grep -q "convert.done"'

# --- ownership and modes as Apache needs them
modes=$(docker exec "$name" sh -c "stat -c '%U %a' $docroot/imagenext/cache$img.webp $docroot/imagenext/.state $docroot/imagenext/.state/effective.toml")
check "files belong to the PHP user, variants 644, state 2770/660 ($(echo $modes | tr '\n' ' '))" 'echo "$modes" | tr "\n" " " | grep -q "^$owner 644 $owner 2770 $owner 660"'

docker exec "$name" cat "$docroot/imagenext/.state/log/imagenext.log" > "$work/imagenext.log" 2>/dev/null
docker logs "$name" > "$work/apache.log" 2>&1
echo "== $env: $pass passed, $fail failed (logs in $work)"
[ "${KEEP:-0}" = 1 ] || docker rm -f "$name" >/dev/null
[ $fail -eq 0 ]
