<?php
/*
 * Unit tests of imagenext.php: plain PHP, no Composer, no web server. PHP 7.4 to 8.4.
 *
 *   php php/tests/unit.php            # with a local PHP
 *   php/tests/unit.sh                 # in docker: php:8.3-cli and php:7.4-cli
 *
 * imagenext.php does not run inx_main() when INX_TEST is defined. Time is injected with $GLOBALS['inx_now'] and
 * starting programs with $GLOBALS['inx_exec'] (see inx_now() / inx_exec_hook()). Whole requests run in a child
 * process (request.php), because inx_send() ends every output buffer.
 */

define('INX_TEST', true);
require __DIR__ . '/../imagenext/imagenext.php';

error_reporting(E_ALL);
set_error_handler(function ($no, $str, $file, $line) {
    if (!(error_reporting() & $no)) {
        return false; // silenced with @
    }
    if (strpos($str, 'Cannot modify header information') !== false || strpos($str, 'headers already sent') !== false) {
        return true; // the CLI has written this runner's output already: headers are not what is tested here
    }
    throw new ErrorException($str, 0, $no, $file, $line);
});

$GLOBALS['T'] = ['pass' => 0, 'fail' => 0, 'filter' => isset($argv[1]) ? $argv[1] : ''];
const TOKEN = 'unit-test-token';

function check($name, $cond, $detail = '')
{
    if ($cond) {
        $GLOBALS['T']['pass']++;
        return;
    }
    $GLOBALS['T']['fail']++;
    echo "  FAIL $name" . ($detail !== '' ? "\n       $detail" : '') . "\n";
}

function eq($name, $want, $got)
{
    check($name, $want === $got, 'want ' . var_export($want, true) . "\n       got  " . var_export($got, true));
}

function group($name, callable $f)
{
    if ($GLOBALS['T']['filter'] !== '' && strpos($name, $GLOBALS['T']['filter']) === false) {
        return;
    }
    echo "== $name\n";
    $before = $GLOBALS['T']['fail'];
    try {
        $f();
    } catch (\Throwable $e) {
        check("$name: no exception", false, get_class($e) . ': ' . $e->getMessage() . ' at ' . $e->getFile() . ':' . $e->getLine());
    }
    unset($GLOBALS['inx_now'], $GLOBALS['inx_exec']);
    $_SERVER = $GLOBALS['SERVER0'];
    $_COOKIE = [];
    $_POST = [];
    $_GET = [];
    if ($GLOBALS['T']['fail'] === $before) {
        echo "  ok\n";
    }
}
$GLOBALS['SERVER0'] = $_SERVER;
$GLOBALS['OB0'] = ob_get_level();

/** A site: <tmp>/site/{img/a.jpg, imagenext/config.php}. Returns [dir of imagenext/, root]. */
function site(array $config = [], $raw = null)
{
    $root = sys_get_temp_dir() . '/inx-unit-' . getmypid() . '-' . (++$GLOBALS['site_n']) . '/site';
    $dir = $root . '/imagenext';
    mkdir($dir, 0777, true);
    mkdir($root . '/img', 0777, true);
    file_put_contents($root . '/img/a.jpg', str_repeat('J', 100));
    touch($root . '/img/a.jpg', 1700000000);
    $config += ['admin_token_sha256' => hash('sha256', TOKEN), 'min_free' => '0'];
    file_put_contents($dir . '/config.php', $raw !== null ? $raw : '<?php return ' . var_export($config, true) . ';');
    return [$dir, $root];
}
$GLOBALS['site_n'] = 0;

function settings(array $config = [])
{
    list($dir) = site($config);
    $s = inx_settings($dir);
    check('settings are valid: ' . implode('; ', $s['errors']), $s['ok']);
    return $s;
}

/** Writes a file with the given mtime. */
function put($path, $data, $mtime)
{
    if (!is_dir(dirname($path))) {
        mkdir(dirname($path), 0777, true);
    }
    file_put_contents($path, $data);
    touch($path, $mtime);
    clearstatcache();
}

function has_error(array $s, $needle)
{
    foreach ($s['errors'] as $e) {
        if (strpos($e, $needle) !== false) {
            return true;
        }
    }
    return false;
}

// -----------------------------------------------------------------------------------------------------------------

group('accept', function () {
    $rows = [
        ['image/avif,image/webp,*/*', true, true],
        ['image/webp', false, true],
        ['IMAGE/WEBP', false, true],
        ['*/*', false, false],
        ['image/*', false, false],
        ['image/webp;q=0', false, false],
        ['image/webp; q=0.0, image/avif', true, false],
        ['image/webp;q=0.5', false, true],
        ['', false, false],
    ];
    foreach ($rows as $r) {
        eq("accepts '$r[0]'", ['avif' => $r[1], 'webp' => $r[2]], inx_accepts($r[0]));
    }
});

group('decide (decide.rs with_files)', function () {
    $T = 1700000000;
    $st = ['mtime' => $T, 'size' => 100];
    $s = settings();
    $c = $s['cache_dir'];
    $d = inx_decide($s, 'img/a.jpg', $st, 'image/webp');
    eq('nothing converted: original, convert, vary', ['action' => 'original', 'convert' => true, 'vary' => true], $d);

    put("$c/img/a.jpg.webp", 'w', $T);
    $d = inx_decide($s, 'img/a.jpg', $st, 'image/avif,image/webp,*/*');
    eq('current webp, accepted', ['variant', 'webp', "$c/img/a.jpg.webp", false], [$d['action'], $d['format'], $d['path'], $d['convert']]);
    eq('current webp, not accepted: original that varies', ['action' => 'original', 'convert' => false, 'vary' => true], inx_decide($s, 'img/a.jpg', $st, '*/*'));
    eq('q=0 refuses', 'original', inx_decide($s, 'img/a.jpg', $st, 'image/webp;q=0')['action']);

    touch("$c/img/a.jpg.webp", $T + 1);
    clearstatcache();
    eq('a variant with another mtime is not current', ['action' => 'original', 'convert' => true, 'vary' => true], inx_decide($s, 'img/a.jpg', $st, 'image/webp'));

    unlink("$c/img/a.jpg.webp");
    put("$c/img/a.jpg.webp.none", '', $T);
    eq('a current mark: original, no conversion, no Vary', ['action' => 'original', 'convert' => false, 'vary' => false], inx_decide($s, 'img/a.jpg', $st, 'image/webp'));
    touch("$c/img/a.jpg.webp.none", $T - 5);
    clearstatcache();
    eq('an old mark: convert again', true, inx_decide($s, 'img/a.jpg', $st, 'image/webp')['convert']);

    $s = settings(['policy' => 'smallest']);
    $c = $s['cache_dir'];
    put("$c/img/a.jpg.webp", str_repeat('w', 50), $T);
    $d = inx_decide($s, 'img/a.jpg', $st, 'image/avif,image/webp');
    eq('smallest, AVIF unknown: the WebP, and convert (Action::Variant { convert: true })', ['variant', 'webp', true], [$d['action'], $d['format'], $d['convert']]);
    put("$c/img/a.jpg.avif", str_repeat('a', 40), $T);
    $d = inx_decide($s, 'img/a.jpg', $st, 'image/avif,image/webp');
    eq('smallest, both made: the smaller (AVIF)', ['variant', 'avif', false], [$d['action'], $d['format'], $d['convert']]);
    eq('smallest, WebP-only client gets the WebP', 'webp', inx_decide($s, 'img/a.jpg', $st, 'image/webp')['format']);
    put("$c/img/a.jpg.avif", str_repeat('a', 60), $T);
    eq('smallest: the WebP when it is smaller', 'webp', inx_decide($s, 'img/a.jpg', $st, 'image/avif,image/webp')['format']);
});

group('response headers', function () {
    $s = settings(['debug_header' => true]);
    eq('variant', ['Vary: Accept', 'X-Imagenext: variant=webp'], inx_response_headers($s, ['action' => 'variant', 'format' => 'webp', 'convert' => false], false));
    eq('variant, converting', ['Vary: Accept', 'X-Imagenext: variant=webp; converting'], inx_response_headers($s, ['action' => 'variant', 'format' => 'webp', 'convert' => true], true));
    eq('original, converting', ['Vary: Accept', 'X-Imagenext: original; reason=not-converted-yet; converting'], inx_response_headers($s, ['action' => 'original', 'convert' => true, 'vary' => true], true));
    eq('original, layout refused: not converting', ['Vary: Accept', 'X-Imagenext: original; reason=not-converted-yet'], inx_response_headers($s, ['action' => 'original', 'convert' => true, 'vary' => true], false));
    eq('original, rejected (no Vary)', ['X-Imagenext: original; reason=rejected'], inx_response_headers($s, ['action' => 'original', 'convert' => false, 'vary' => false], false));
    $s['debug_header'] = false;
    eq('no debug header', ['Vary: Accept'], inx_response_headers($s, ['action' => 'original', 'convert' => true, 'vary' => true], true));
    eq('nothing at all', [], inx_response_headers($s, ['action' => 'original', 'convert' => false, 'vary' => false], false));
});

group('send plan: 200, HEAD, 304, ranges', function () {
    $st = ['size' => 100, 'mtime' => 1700000000];
    $etag = '"64-6553f100"';
    $lm = gmdate('D, d M Y H:i:s', 1700000000) . ' GMT';
    $names = function ($p) {
        return array_map(function ($h) {
            return $h[0];
        }, $p['headers']);
    };
    $p = inx_send_plan($st, 'image/jpeg', ['Vary: Accept'], 5, '', []);
    eq('200 headers in order', ['Content-Type: image/jpeg', "Last-Modified: $lm", "ETag: $etag", 'Accept-Ranges: bytes', 'Vary: Accept', 'Cache-Control: public, max-age=5', 'Content-Length: 100'], $names($p));
    eq('extra headers do not replace', false, $p['headers'][4][1]);
    eq('200 body', [200, 0, 100, true], [$p['status'], $p['start'], $p['length'], $p['body']]);
    eq('no Cache-Control without a max-age', false, in_array('Cache-Control: public, max-age=5', $names(inx_send_plan($st, 'image/jpeg', [], null, '', [])), true));
    eq('variant ETag carries the format', '"64-6553f100-webp"', substr($names(inx_send_plan($st, 'image/webp', [], null, 'webp', []))[2], 6));
    $p = inx_send_plan($st, 'image/jpeg', [], null, '', ['REQUEST_METHOD' => 'HEAD']);
    eq('HEAD: Content-Length, no body', [200, false, true], [$p['status'], $p['body'], in_array('Content-Length: 100', $names($p), true)]);

    eq('If-None-Match equal: 304', 304, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_NONE_MATCH' => $etag])['status']);
    eq('If-None-Match in a list: 304', 304, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_NONE_MATCH' => "\"x\", $etag"])['status']);
    eq('If-None-Match weak: 304', 304, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_NONE_MATCH' => "W/$etag"])['status']);
    eq('If-None-Match *: 304', 304, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_NONE_MATCH' => '*'])['status']);
    $p = inx_send_plan($st, 'image/jpeg', ['Vary: Accept'], 5, '', ['HTTP_IF_NONE_MATCH' => $etag]);
    eq('304 keeps Vary and Cache-Control, no Content-Length', [true, true, false, false], [in_array('Vary: Accept', $names($p), true), in_array('Cache-Control: public, max-age=5', $names($p), true), in_array('Content-Length: 100', $names($p), true), $p['body']]);
    eq('If-None-Match other: 200', 200, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_NONE_MATCH' => '"other"'])['status']);
    eq('If-Modified-Since = mtime: 304', 304, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_MODIFIED_SINCE' => $lm])['status']);
    eq('If-Modified-Since older: 200', 200, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_MODIFIED_SINCE' => gmdate('D, d M Y H:i:s', 1600000000) . ' GMT'])['status']);
    eq('If-None-Match wins over If-Modified-Since', 200, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_NONE_MATCH' => '"other"', 'HTTP_IF_MODIFIED_SINCE' => $lm])['status']);
    eq('If-Modified-Since garbage: 200', 200, inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_IF_MODIFIED_SINCE' => 'yesterday-ish?'])['status']);

    $r = function ($range, array $more = []) use ($st, $names) {
        $p = inx_send_plan($st, 'image/jpeg', [], null, '', ['HTTP_RANGE' => $range] + $more);
        $cr = '';
        $cl = '';
        foreach ($names($p) as $h) {
            if (strpos($h, 'Content-Range: ') === 0) {
                $cr = substr($h, 15);
            }
            if (strpos($h, 'Content-Length: ') === 0) {
                $cl = substr($h, 16);
            }
        }
        return [$p['status'], $p['start'], $p['length'], $cr, $cl];
    };
    eq('bytes=0-9', [206, 0, 10, 'bytes 0-9/100', '10'], $r('bytes=0-9'));
    eq('bytes=90- (open end)', [206, 90, 10, 'bytes 90-99/100', '10'], $r('bytes=90-'));
    eq('bytes=-5 (suffix)', [206, 95, 5, 'bytes 95-99/100', '5'], $r('bytes=-5'));
    eq('bytes=-500 (suffix longer than the file)', [206, 0, 100, 'bytes 0-99/100', '100'], $r('bytes=-500'));
    eq('bytes=50-500 (end clipped)', [206, 50, 50, 'bytes 50-99/100', '50'], $r('bytes=50-500'));
    eq('bytes=100- (past the end): 416', [416, 0, 0, 'bytes */100', ''], $r('bytes=100-'));
    eq('bytes=9-5: 416', 416, $r('bytes=9-5')[0]);
    eq('several ranges: the whole file', [200, 0, 100, '', '100'], $r('bytes=0-1,5-6'));
    eq('not bytes: the whole file', 200, $r('items=0-1')[0]);
    eq('If-Range with the ETag: the range', 206, $r('bytes=0-9', ['HTTP_IF_RANGE' => $etag])[0]);
    eq('If-Range with the date: the range', 206, $r('bytes=0-9', ['HTTP_IF_RANGE' => $lm])[0]);
    eq('If-Range of another version: the whole file', [200, 0, 100, '', '100'], $r('bytes=0-9', ['HTTP_IF_RANGE' => '"old"']));
    $p = inx_send_plan(['size' => 0, 'mtime' => 1], 'image/gif', [], null, '', []);
    eq('empty file: 200, length 0', [200, 0], [$p['status'], $p['length']]);
});

group('paths: URL to rel (layout.rs rules)', function () {
    $rows = [
        ['/img/a.jpg', 'img/a.jpg', ''],
        ['/img/my%20photo.jpg', 'img/my photo.jpg', ''],
        ['/img//a.jpg', 'img/a.jpg', ''],
        ['/img/%E5%86%99%E7%9C%9F.jpg', 'img/写真.jpg', ''],
        ['/img/../etc/a.jpg', null, 'traversal'],
        ['/img/%2e%2e/a.jpg', null, 'traversal'],
        ['/img/./a.jpg', null, 'traversal'],
        ['/img/a%2Fb.jpg', null, 'traversal'],
        ['/img/a%5Cb.jpg', null, 'traversal'],
        ['/img/..%5Ca.jpg', null, 'traversal'],
        ['/img/a\\b.jpg', null, 'traversal'],
        ['/img/a%00.jpg', null, 'bad character'],
        ['/img/a%0a.jpg', null, 'bad character'],
        ['/C:/a.jpg', null, 'bad character'],
        ['/img/a%3A.jpg', null, 'bad character'],
        ['/img/a%22.jpg', null, 'bad character'],
        ['/img/a%3F.jpg', null, 'bad character'],
        ['/img/a*.jpg', null, 'bad character'],
        ['/img/%FF.jpg', null, 'not UTF-8'],
        ['/img/%C0%AE%C0%AE/a.jpg', null, 'not UTF-8'],
        ['/', null, 'empty'],
        ['/other/a.jpg', null, 'outside the site', '/site/'],
        ['/site/img/a.jpg', 'img/a.jpg', '', '/site/'],
        ['/img/%252e%252e/a.jpg', 'img/%2e%2e/a.jpg', ''],
        ['/img/A.JPG', 'img/A.JPG', ''],
        ['/img/a.jfif', 'img/a.jfif', ''],
        ['/wp-config.php', null, 'not an image'],
        ['/imagenext/config.php', null, 'not an image'],
        ['/imagenext/img/a.jpg.webp', null, 'not an image'],
        ['/img/README', null, 'not an image'],
        ['/img/.htaccess', null, 'not an image'],
    ];
    foreach ($rows as $r) {
        $rel = inx_rel_from_url($r[0], isset($r[3]) ? $r[3] : '/', $why);
        eq("rel of $r[0]", [$r[1], $r[2]], [$rel, $why]);
    }
    eq('base url, site at the root', '/', inx_base_url('/imagenext/imagenext.php'));
    eq('base url, site in a directory', '/blog/', inx_base_url('/blog/imagenext/imagenext.php'));
});

group('scope: extensions, dot files, cache, exclude', function () {
    $s = settings(['exclude' => ['members/**', '*.gif', 'tmp/*.png']]);
    $rows = [
        ['img/a.jpg', true],
        ['img/A.JPG', true],
        ['img/a.jpeg', true],
        ['img/a.png', true],
        ['img/a.webp', false],
        ['img/jpg', false],
        ['img/.jpg', false],
        ['img/.hidden.jpg', false],
        ['.git/a.jpg', false],
        ['img/.well-known/a.png', false],
        ['members/a.jpg', false],
        ['members/x/y/a.jpg', false],
        ['img/anim.gif', false],
        ['tmp/a.png', false],
        ['tmp/x/a.png', false], // `*` crosses `/` (globset default)
        ['img/tmp/a.png', true],
        ['imagenext/cache/img/a.jpg', false],
        ['imagenext/.state/a.jpg', false],
    ];
    foreach ($rows as $r) {
        eq("in scope: $r[0]", $r[1], inx_in_scope($s, $r[0]));
    }
});

group('globs', function () {
    $rows = [
        ['members/**', 'members/a.jpg', true],
        ['members/**', 'members/a/b.jpg', true],
        ['members/**', 'other/members/a.jpg', false],
        ['**/thumbs/*', 'a/b/thumbs/c.jpg', true],
        ['**/thumbs/*', 'thumbs/c.jpg', true],
        ['img/?.jpg', 'img/a.jpg', true],
        ['img/?.jpg', 'img/ab.jpg', false],
        ['{a,b}/*.jpg', 'b/x.jpg', true],
        ['{a,b}/*.jpg', 'c/x.jpg', false],
        ['img/[ab].jpg', 'img/b.jpg', true],
        ['img/[!ab].jpg', 'img/b.jpg', false],
        ['img/[!ab].jpg', 'img/c.jpg', true],
        ['a.b/*', 'axb/c', false],
        ['#/*', '#/x', true],
    ];
    foreach ($rows as $r) {
        $re = inx_glob_regex($r[0]);
        eq("glob $r[0] ~ $r[1]", $r[2], $re !== null && preg_match($re, $r[1]) === 1);
    }
    foreach (['', 'img/[abc', '{a,b', 7] as $bad) {
        eq('invalid glob ' . var_export($bad, true), null, inx_glob_regex($bad));
    }
});

group('config.php: loading', function () {
    list($dir) = site([], "\xEF\xBB\xBF<?php return ['admin_token_sha256' => '" . hash('sha256', TOKEN) . "'];");
    $s = inx_settings($dir);
    check('a BOM is reported', !$s['ok'] && has_error($s, 'BOM'), implode('; ', $s['errors']));
    check('a BOM: not loaded', !$s['loaded']);
    list($dir) = site([], "\n<?php return [];");
    check('text before <?php is reported', has_error(inx_settings($dir), 'printed text'));
    list($dir) = site([], "<?php return ['policy' => 'webp' 'x'];");
    $s = inx_settings($dir);
    check('a parse error is reported with its line, not thrown', has_error($s, 'config.php: ') && has_error($s, '(line 1)'), implode('; ', $s['errors']));
    check('a parse error falls back to the defaults', $s['policy'] === 'webp' && $s['root'] !== '');
    list($dir) = site([], "<?php return 'x';");
    check('not an array', has_error(inx_settings($dir), 'must return an array'));
    list($dir) = site([], "<?php throw new RuntimeException('boom');");
    check('an exception is reported', has_error(inx_settings($dir), 'boom'));
    list($dir) = site();
    unlink("$dir/config.php");
    check('a missing config.php', has_error(inx_settings($dir), 'missing'));
    list($dir) = site([], "<?php\nreturn ['admin_token_sha256' => '" . hash('sha256', TOKEN) . "'];\n?>\n\n");
    check('text after `return` is never output', inx_settings($dir)['ok']);
    list($dir) = site([], "<?php \$a = 1; ?>\n\n<?php return ['admin_token_sha256' => '" . hash('sha256', TOKEN) . "'];");
    check('a blank line between two PHP blocks is', has_error(inx_settings($dir), 'printed text'));
    check('the output buffer level is restored', ob_get_level() === $GLOBALS['OB0']);
});

group('config.php: validation', function () {
    $bad = [
        [['policy' => 'jpeg'], 'policy must be'],
        [['min_saving' => 1], 'min_saving must be'],
        [['min_saving' => '0.1'], 'min_saving must be a number'],
        [['extensions' => ['jpg', 'bmp']], 'bmp is not a supported input'],
        [['extensions' => []], 'extensions is empty'],
        [['extensions' => 'jpg'], 'extensions must be a list'],
        [['exclude' => ['a' => 'b/**']], 'exclude must be a list'],
        [['exclude' => ['[x']], "exclude '[x'"],
        [['jobs' => 0], 'jobs must be at least 1'],
        [['jobs' => -1], 'jobs must be a whole number'],
        [['jobs' => '2'], 'jobs must be a whole number'],
        [['debug_header' => 'yes'], 'debug_header must be true or false'],
        [['short_cache' => '5 parsecs'], 'short_cache'],
        [['long_cache' => -5], 'long_cache must be a duration'],
        [['min_free' => '1TB'], 'min_free'],
        [['file_mode' => '0400'], 'file_mode 0400 must give the owner read and write'],
        [['file_mode' => 644], 'file_mode must be an octal string'],
        [['dir_mode' => '0600'], 'dir_mode 0600 must give the owner rwx'],
        [['dir_mode' => '01777'], 'not a mode'],
        [['group' => ' '], 'group is empty'],
        [['serve' => 'apache'], 'serve must be php or direct'],
        [['background' => 'on'], 'background must be auto or off'],
        [['records' => 'on'], 'records must be auto or off'],
        [['icc' => 'drop'], 'icc must be keep or convert-to-srgb'],
        [['webp' => ['quality' => 101]], 'webp.quality must be 0..=100'],
        [['webp' => ['preset' => 'x']], 'unknown setting `webp.preset`'],
        [['webp' => [80]], '`webp` must be an array of settings'],
        [['avif' => ['threads' => 300]], 'avif.threads must be 0..=256'],
        [['log' => ['level' => 'trace']], 'log.level must be'],
        [['log' => ['format' => 'xml']], 'log.format must be'],
        [['log' => ['max_size_mb' => 0]], 'log.max_size_mb must be at least 1'],
        [['listen' => ':8090'], 'is a setting of imagenext-server'],
        [['inventory' => '1h'], 'is a setting of imagenext-watch'],
        [['colour' => 'red'], 'unknown setting `colour`'],
        [['admin_token_sha256' => ''], 'is required'],
        [['admin_token_sha256' => 'abc'], 'must be 64 hexadecimal'],
        [['cache_dir' => '..'], 'cache_dir'],
        [['cache_dir' => '../..'], 'must not be root or one of its parents'],
        [['state_dir' => 'cache/state'], 'must be separate directories'],
        [['cache_dir' => '.state'], 'must be separate directories'],
    ];
    foreach ($bad as $b) {
        list($dir) = site($b[0]);
        $s = inx_settings($dir);
        check('refused: ' . json_encode($b[0]), !$s['ok'] && has_error($s, $b[1]), implode('; ', $s['errors']));
    }

    $s = settings(['admin_token_sha256' => strtoupper(hash('sha256', TOKEN)) . ' ']);
    eq('the token is lower-cased and trimmed', hash('sha256', TOKEN), $s['token']);
    $s = settings(['short_cache' => '1h30m', 'long_cache' => 86400, 'min_free' => '500MB', 'file_mode' => '0664', 'dir_mode' => '0775', 'extensions' => ['JPG', 'png']]);
    eq('durations', [5400, 86400], [$s['short_cache'], $s['long_cache']]);
    eq('size', 500 * 1048576, $s['min_free']);
    eq('modes', [0664, 0775], [$s['file_mode'], $s['dir_mode']]);
    eq('extensions lower-cased', ['jpg', 'png'], $s['extensions']);
    $s = settings();
    eq('defaults', ['webp', ['webp'], null, null, 1, 0, 'auto', 'php', 0644, 0755, false], [$s['policy'], $s['formats'], $s['short_cache'], $s['long_cache'], $s['jobs'], $s['min_free'], $s['background'], $s['serve'], $s['file_mode'], $s['dir_mode'], $s['debug_header']]);
    eq('default paths', [dirname($s['dir']), $s['dir'] . '/cache', $s['dir'] . '/.state', $s['dir'] . '/.state/log/imagenext.log'], [$s['root'], $s['cache_dir'], $s['state_dir'], $s['log']['file']]);
    eq('smallest tries AVIF first', ['avif', 'webp'], settings(['policy' => 'smallest'])['formats']);
    $s = settings(['cache_dir' => '/var/cache/x/../inx', 'state_dir' => 'st']);
    eq('paths are normalized and resolved against imagenext/', ['/var/cache/inx', $s['dir'] . '/st'], [$s['cache_dir'], $s['state_dir']]);

    $e = [];
    eq('duration: digits', 30, inx_parse_duration('30', 'k', $e));
    eq('duration: 2d', 172800, inx_parse_duration('2d', 'k', $e));
    eq('duration: empty is an error', [null, 1], [inx_parse_duration('', 'k', $e), count($e)]);
    $e = [];
    eq('duration: wrong order is an error', null, inx_parse_duration('5m1h', 'k', $e));
    $e = [];
    eq('size: 0 disables', 0, inx_parse_size('0', $e));
    eq('size: case', 2048, inx_parse_size('2kb', $e));
    eq('normalize', ['/a/c', 'a/c', '../a', '/'], [inx_normalize('/a/./b/../c/'), inx_normalize('a//b/../c'), inx_normalize('../a'), inx_normalize('/../..')]);
    eq('inside', [true, false, false, true, false], [inx_inside('/a/b', '/a'), inx_inside('/a', '/a'), inx_inside('/ab', '/a'), inx_inside('/a', '/'), inx_inside('/', '/')]);
    eq('site name', ['var-www-html', 'root'], [inx_site_name('/var/www/html'), inx_site_name('/')]);
});

group('effective.toml', function () {
    $s = settings(['policy' => 'smallest', 'webp' => ['quality' => 80, 'lossless_png' => true], 'avif' => ['quality' => 55], 'exclude' => ['a "b"/**'], 'short_cache' => '5s', 'long_cache' => 60, 'min_saving' => 0.1]);
    $t = inx_effective_text($s);
    foreach ([
        'form = "php"', 'policy = "smallest"', 'serve = "php"', 'exclude = ["a \\"b\\"/**"]', 'short_cache = "5s"', 'long_cache = 60',
        'min_saving = 0.1', "[webp]\nquality = 80.0\nlossless_png = true", "[avif]\nquality = 55", '[log]', 'file = "' . $s['state_dir'] . '/log/imagenext.log"',
        'root = "' . $s['root'] . '"',
    ] as $line) {
        check("effective.toml has $line", strpos($t, $line) !== false, $t);
    }
    // The hash signs the admin cookie: it stays in config.php (executed, never served), the converter does not need it.
    check('effective.toml has no admin_token_sha256', strpos($t, 'admin_token') === false && strpos($t, hash('sha256', TOKEN)) === false, $t);
    check('no unset keys', strpos($t, 'jobs') === false);
    eq('toml strings escape control characters', '"a\\nb\\t\\\\"', inx_toml_string("a\nb\t\\"));
    eq('float 1e-5 stays a float', true, strpbrk(inx_toml_value('float', 0.00001), '.eE') !== false);

    eq('written', true, inx_write_effective($s));
    eq('unchanged: not written again', false, inx_write_effective($s));
    eq('file mode 0660', 0660, fileperms($s['state_dir'] . '/effective.toml') & 0777);
    check('no temporary file left', count(glob($s['state_dir'] . '/effective.toml.tmp*')) === 0);
    // The request path writes it again only when config.php is newer.
    $e = $s['state_dir'] . '/effective.toml';
    touch($e, time() + 100);
    file_put_contents($e, "edited\n");
    touch($e, time() + 100);
    clearstatcache();
    eq('newer than config.php: left alone', false, inx_sync_effective($s, $m));
    eq('... and its mtime reported', time() + 100, $m);
    touch($s['dir'] . '/config.php', time() + 200);
    clearstatcache();
    eq('config.php newer: rewritten', true, inx_sync_effective($s, $m));
    eq('... with the settings', inx_effective_text($s), file_get_contents($e));
});

group('layout state (settings file)', function () {
    $s = settings();
    eq('no settings: usable', true, inx_layout_state($s));
    put($s['state_dir'] . '/settings', "layout = 2\ncache_dir = {$s['cache_dir']}\n", time());
    eq('other layout', 'cache.layout', inx_layout_state($s)[0]);
    put($s['state_dir'] . '/settings', "layout = 3\r\ncache_dir = /elsewhere\r\n", time());
    eq('other cache_dir', 'state.mismatch', inx_layout_state($s)[0]);
    put($s['state_dir'] . '/settings', "layout = 3\nconversion = abc\ncache_dir = {$s['cache_dir']}\n", time());
    eq('ours', true, inx_layout_state($s));
});

group('slots and disk', function () {
    $GLOBALS['inx_now'] = 1800000000;
    $s = settings(['jobs' => 2]);
    eq('no slots directory: free', false, inx_slots_busy($s, 'img/a.jpg'));
    put($s['state_dir'] . '/slots/0.lock', "pid=1\nhost=h\npath=img/a.jpg\n", 1800000000 - 10);
    eq('this image is being converted', 'converting', inx_slots_busy($s, 'img/a.jpg'));
    eq('one of two slots taken', false, inx_slots_busy($s, 'img/b.jpg'));
    put($s['state_dir'] . '/slots/1.lock', "pid=1\npath=img/c.jpg\n", 1800000000);
    eq('both taken: busy', 'busy', inx_slots_busy($s, 'img/b.jpg'));
    $GLOBALS['inx_now'] = 1800000000 + INX_STALE_AFTER;
    eq('not refreshed for 5 minutes: stale, free', false, inx_slots_busy($s, 'img/a.jpg'));
    $s['jobs'] = 1;
    $GLOBALS['inx_now'] = 1800000000;
    eq('only the first `jobs` slots count', 'converting', inx_slots_busy($s, 'img/a.jpg'));
    eq('jobs 1: busy', 'busy', inx_slots_busy($s, 'img/b.jpg'));

    // Issue #4: a deploy rewrote img/b.jpg without changing it; its variant keeps the old time.
    $b = $s['root'] . '/img/b.jpg';
    $wv = $s['cache_dir'] . '/img/b.jpg.' . $s['formats'][0];
    put($b, 'jpeg', 1700000000);
    eq('never converted: wait for a slot', false, inx_worth_starting_when_busy($s, 'img/b.jpg'));
    foreach ($s['formats'] as $f) {
        put($s['cache_dir'] . "/img/b.jpg.$f", 'v', 1700000000);
    }
    eq('current variants: nothing to do', false, inx_worth_starting_when_busy($s, 'img/b.jpg'));
    touch($b, 1800000000);
    eq('rewritten by a deploy: start it although busy', true, inx_worth_starting_when_busy($s, 'img/b.jpg'));
    $off = $s;
    $off['user']['records'] = 'off';
    eq('... not with records off (no digest)', false, inx_worth_starting_when_busy($off, 'img/b.jpg'));
    put($s['state_dir'] . '/restamp.lock', "pid=1\n", 1800000000 - 10);
    eq('... unless the site is being re-stamped', false, inx_worth_starting_when_busy($s, 'img/b.jpg'));
    $GLOBALS['inx_now'] = 1800000000 + INX_STALE_AFTER;
    eq('... a lock not refreshed for 5 minutes does not count', true, inx_worth_starting_when_busy($s, 'img/b.jpg'));
    $GLOBALS['inx_now'] = 1800000000;
    unlink($s['state_dir'] . '/restamp.lock');
    unlink($wv);
    unset($wv);

    eq('min_free 0: always ok', true, inx_disk_ok($s));
    $s['min_free'] = PHP_INT_MAX;
    eq('below min_free: not ok', false, inx_disk_ok($s));
    check('... marks disk.low', is_file($s['state_dir'] . '/disk.low'));
    check('... and logs it once', substr_count((string) @file_get_contents($s['log']['file']), 'disk.low') === 1);
    inx_disk_ok($s);
    check('... not twice', substr_count((string) @file_get_contents($s['log']['file']), 'disk.low') === 1);
    $s['min_free'] = 1;
    eq('free again', true, inx_disk_ok($s));
    check('... disk.ok logged, marker removed', !is_file($s['state_dir'] . '/disk.low') && strpos(file_get_contents($s['log']['file']), 'disk.ok') !== false);
    eq('bytes', ['1.5GB', '2MB', '1KB', '10B'], [inx_bytes(1610612736), inx_bytes(2097152), inx_bytes(1024), inx_bytes(10)]);
});

group('logging and folding', function () {
    $GLOBALS['inx_now'] = 1800000000;
    $s = settings(['log' => ['level' => 'warn']]);
    inx_log($s, 'info', 'x.info', ['path' => 'a']);
    check('below the level: nothing', !is_file($s['log']['file']));
    for ($i = 0; $i < 3; $i++) {
        inx_log($s, 'error', 'fs.error', ['path' => 'img/a.jpg', 'error' => 'denied']);
    }
    eq('identical errors folded within a minute', 1, substr_count(file_get_contents($s['log']['file']), 'fs.error'));
    $GLOBALS['inx_now'] += INX_FOLD_WINDOW;
    inx_log($s, 'error', 'fs.error', ['path' => 'img/a.jpg', 'error' => 'denied']);
    check('after the window: logged with repeated=2', strpos(file_get_contents($s['log']['file']), 'repeated=2') !== false, file_get_contents($s['log']['file']));
    inx_log($s, 'warn', 'x.warn', ['note' => 'a b', 'empty' => '', 'flag' => true]);
    check('text values with spaces are quoted', strpos(file_get_contents($s['log']['file']), 'note="a b" empty="" flag=true') !== false, file_get_contents($s['log']['file']));
    inx_log($s, 'warn', 'x.forge', ['path' => "a.jpg\n2026-01-01T00:00:00Z ERROR forged\x1b\xe2\x80\xa8\xe2\x80\xae\xe2\x81\xa6\xc2\x85é", 'error' => "x\ry"]);
    $log = file_get_contents($s['log']['file']);
    check('control characters are escaped: one event, one line', strpos($log, 'a.jpg\\n2026-01-01T00:00:00Z ERROR forged\\u{1b}\\u{2028}\\u{202e}\\u{2066}\\u{85}é error=x\\ry') !== false && strpos($log, "\n2026-01-01") === false, $log);
    $s = settings(['log' => ['format' => 'json', 'max_size_mb' => 1, 'keep' => 1]]);
    inx_log($s, 'info', 'x.info', ['path' => 'p']);
    $j = json_decode(trim(file_get_contents($s['log']['file'])), true);
    eq('json lines', ['info', 'x.info', 'php', 'p'], [$j['level'], $j['event'], $j['form'], $j['path']]);
    // Rotation at max_size_mb, keeping `keep` old files.
    file_put_contents($s['log']['file'], str_repeat('x', 1048576));
    inx_log($s, 'info', 'x.rotated', []);
    check('rotated to .1', is_file($s['log']['file'] . '.1') && strpos(file_get_contents($s['log']['file']), 'x.rotated') !== false);
    file_put_contents($s['log']['file'], str_repeat('x', 1048576));
    inx_log($s, 'info', 'x.again', []);
    check('keep 1: no .2', !is_file($s['log']['file'] . '.2'));
});

group('starting the converter (injected exec)', function () {
    $calls = [];
    $requests = [];
    $GLOBALS['inx_exec'] = function ($kind, $args, $stdin = null) use (&$calls, &$requests) {
        $calls[] = [$kind, $args];
        $requests[] = $stdin === null ? null : [basename(dirname($stdin)), (string) file_get_contents($stdin)];
        return true;
    };
    $s = settings();
    inx_start_conversion($s, 'img/a.jpg');
    check('no bundled binary: logged, nothing started', !$calls && strpos((string) @file_get_contents($s['log']['file']), 'convert.spawn_failed') !== false);
    inx_binary($s['dir'], $platform);
    put($s['dir'] . "/bin/$platform/imagenext-batch", "#!/bin/sh\n", time());
    chmod($s['dir'] . "/bin/$platform/imagenext-batch", 0644);
    inx_start_conversion($s, 'img/a.jpg');
    eq('started: imagenext-batch convert --config <state>/effective.toml --stdin', [['spawn', [$s['dir'] . "/bin/$platform/imagenext-batch", 'convert', '--config', $s['state_dir'] . '/effective.toml', '--stdin']]], $calls);
    eq('... the path on its standard input, from .state/requests', [['requests', "img/a.jpg\n"]], $requests);
    $calls = [];
    $requests = [];
    $evil = "img/'; touch x; '\$(id)`id`.jpg";
    inx_start_conversion($s, $evil);
    check('a path from a request is never an argument', count($calls) === 1 && !in_array($evil, $calls[0][1], true)
        && strpos(implode(' ', $calls[0][1]), 'touch') === false, json_encode($calls));
    eq('... it reaches standard input as it is', [['requests', $evil . "\n"]], $requests);
    check('the executable bit an FTP client dropped is restored', is_executable($s['dir'] . "/bin/$platform/imagenext-batch"));
    $calls = [];
    put($s['state_dir'] . '/slots/0.lock', "path=img/b.jpg\n", time());
    inx_start_conversion($s, 'img/a.jpg');
    eq('every slot busy: nothing started', [], $calls);
    unlink($s['state_dir'] . '/slots/0.lock');
    $s['min_free'] = PHP_INT_MAX;
    inx_start_conversion($s, 'img/a.jpg');
    eq('free space low: nothing started', [], $calls);
    $s['min_free'] = 0;
    $GLOBALS['inx_exec'] = function ($kind, $args) {
        return false;
    };
    $before = glob($s['state_dir'] . '/requests/*.req');
    inx_start_conversion($s, 'img/a.jpg');
    eq('a failed start removes its request file', $before, glob($s['state_dir'] . '/requests/*.req'));
    check('a failed start is logged with the path', preg_match('/convert\.spawn_failed img\/a\.jpg/', file_get_contents($s['log']['file'])) === 1, file_get_contents($s['log']['file']));
    eq('disabled functions', [true, false], [inx_disabled('no_such_function_here'), inx_disabled('strlen')]);
});

group('spawning through a real shell: standard input from the request file', function () {
    unset($GLOBALS['inx_exec']);
    $s = settings();
    $prog = $s['dir'] . '/fake-batch';
    // Records its arguments and its standard input.
    put($prog, "#!/bin/sh\nprintf '%s|' \"\$@\" > \"\$0.args\"\ncat > \"\$0.in\"\n", time());
    chmod($prog, 0755);
    $evil = "img/'; touch pwned; '\$(touch pwned)`touch pwned`.jpg";
    foreach (['proc_open', 'exec', 'shell_exec', 'popen'] as $method) {
        @unlink("$prog.args");
        @unlink("$prog.in");
        $req = inx_request_file($s, $evil);
        $started = inx_spawn($method, [$prog, 'convert', '--stdin'], inx_stderr_file($s), $req);
        for ($i = 0; $i < 100 && !is_file("$prog.in"); $i++) {
            usleep(20000);
        }
        usleep(50000);
        eq("$method: started; arguments, standard input, request file removed", [true, 'convert|--stdin|', $evil . "\n", false],
            [$started, (string) @file_get_contents("$prog.args"), (string) @file_get_contents("$prog.in"), is_file($req)]);
    }
    check('nothing in the path ran', !glob($s['dir'] . '/pwned') && !is_file(getcwd() . '/pwned'));
});

group('rebuild after a settings change (injected time and exec)', function () {
    $s = settings();
    $set = $s['state_dir'] . '/settings';
    $eff = $s['state_dir'] . '/effective.toml';
    inx_write_effective($s);
    eq('no settings yet: nothing to check', false, inx_settings_unchecked($s, 1000));
    eq('no effective.toml: nothing to check', false, inx_settings_unchecked($s, false));
    put($set, "layout = 3\n", 1000);
    eq('settings older than effective.toml: unchecked', true, inx_settings_unchecked($s, 1001));
    eq('same second: checked', false, inx_settings_unchecked($s, 1000));

    // status --json says current: settings is touched to now (never before effective.toml).
    $answer = [0, '{"reset_needed": false, "originals": 4, "unconverted": 1}', ''];
    $calls = [];
    $GLOBALS['inx_exec'] = function ($kind, $args) use (&$answer, &$calls) {
        $calls[] = [$kind, $args];
        return $kind === 'run' ? $answer : true;
    };
    $GLOBALS['inx_now'] = 2000;
    eq('current: false', false, inx_check_settings($s, '/bin/batch', 1500));
    clearstatcache();
    eq('settings touched to now', 2000, filemtime($set));
    eq('status --json --config', ['run', ['/bin/batch', 'status', '--json', '--config', $eff]], $calls[0]);
    $GLOBALS['inx_now'] = 100;
    inx_check_settings($s, '/bin/batch', 1500);
    clearstatcache();
    eq('a clock behind effective.toml: not before it', 1500, filemtime($set));
    check('which counts as checked', !inx_settings_unchecked($s, 1500));
    // Checked in the second effective.toml was written: a config.php uploaded in the next second is still noticed
    // (settings used to be set one second ahead, which hid it; found by php/tests/run.sh).
    $GLOBALS['inx_now'] = 1500;
    inx_check_settings($s, '/bin/batch', 1500);
    clearstatcache();
    eq('checked at once: settings = now', 1500, filemtime($set));
    check('a change in the next second: unchecked again', inx_settings_unchecked($s, 1501));
    $answer = [0, '{"reset_needed": true}', ''];
    eq('stale: true', true, inx_check_settings($s, '/bin/batch', 1500));
    $answer = [2, '', "imagenext-batch: state.mismatch\n"];
    eq('failure: the message', 'imagenext-batch status failed (exit 2): imagenext-batch: state.mismatch', inx_check_settings($s, '/bin/batch', 1500));
    $answer = [0, 'not json', ''];
    check('not JSON: an error', is_string(inx_check_settings($s, '/bin/batch', 1500)));

    // The lock: one rebuild at a time, stale after INX_STALE_AFTER.
    $GLOBALS['inx_now'] = time();
    eq('lock taken', true, inx_take_rebuild_lock($s));
    eq('lock held', [false, true], [inx_take_rebuild_lock($s), inx_rebuilding($s)]);
    $GLOBALS['inx_now'] = time() + INX_STALE_AFTER;
    eq('a stale lock is taken over', true, inx_take_rebuild_lock($s));
    unlink(inx_rebuild_lock_path($s));
    $GLOBALS['inx_now'] = time();

    // inx_start_rebuild needs a bundled binary (not run: the hook answers).
    inx_binary($s['dir'], $platform);
    put($s['dir'] . "/bin/$platform/imagenext-batch", "#!/bin/sh\n", time());
    chmod($s['dir'] . "/bin/$platform/imagenext-batch", 0755);
    $calls = [];
    $answer = [0, '{"reset_needed": false}', ''];
    inx_start_rebuild($s, 1500);
    eq('current: only status, lock released', [['run'], false], [array_map(function ($c) {
        return $c[0];
    }, $calls), is_file(inx_rebuild_lock_path($s))]);

    $calls = [];
    $answer = [0, '{"reset_needed": true}', ''];
    inx_start_rebuild($s, 1500);
    eq('stale: status, then the background job', ['run', 'spawn'], array_map(function ($c) {
        return $c[0];
    }, $calls));
    $job = $calls[1][1];
    eq('the job: sh -c <script> sh <lock> <bin> <effective.toml>', ['sh', '-c', 'sh', inx_rebuild_lock_path($s), $s['dir'] . "/bin/$platform/imagenext-batch", $eff], [$job[0], $job[1], $job[3], $job[4], $job[5], $job[6]]);
    check('the job resets, then runs in slices', strpos($job[2], 'reset --yes --quiet') !== false && strpos($job[2], 'run --quiet --max-time ' . INX_RUN_SLICE) !== false);
    check('the lock stays for the job (it removes it)', is_file(inx_rebuild_lock_path($s)));
    check('config.stale logged', strpos(file_get_contents($s['log']['file']), 'config.stale') !== false);
    $calls = [];
    inx_start_rebuild($s, 1500);
    eq('while it runs: nothing more', [], $calls);

    unlink(inx_rebuild_lock_path($s));
    $answer = [1, '', 'boom'];
    inx_start_rebuild($s, 1500);
    check('a failed check keeps the lock (retried in 5 minutes)', is_file(inx_rebuild_lock_path($s)));
    check('... and is logged', strpos(file_get_contents($s['log']['file']), 'retried in 5 minutes') !== false);

    unlink(inx_rebuild_lock_path($s));
    $s['background'] = 'off';
    eq('background off: no rebuild from requests', false, inx_can_rebuild($s));
    $s['background'] = 'auto';
    eq('background auto with a binary: rebuild', true, inx_can_rebuild($s));
});

group('admin: token, cookie, CSRF, login limit', function () {
    $s = settings();
    $GLOBALS['inx_now'] = 1800000000;
    $exp = 1800000000 + 3600;
    $_COOKIE['imagenext_admin'] = inx_cookie_value($s, $exp);
    eq('a fresh cookie', true, inx_authenticated($s));
    $GLOBALS['inx_now'] = $exp;
    eq('expired', false, inx_authenticated($s));
    $GLOBALS['inx_now'] = 1800000000;
    $_COOKIE['imagenext_admin'] = ($exp + 999999) . substr(inx_cookie_value($s, $exp), strlen((string) $exp));
    eq('a longer expiry with the old signature', false, inx_authenticated($s));
    $_COOKIE['imagenext_admin'] = 'garbage';
    eq('garbage', false, inx_authenticated($s));
    $_COOKIE['imagenext_admin'] = [];
    eq('an array cookie is not an error', false, @inx_authenticated($s));
    $other = settings(['admin_token_sha256' => hash('sha256', 'other')]);
    $_COOKIE['imagenext_admin'] = inx_cookie_value($other, $exp);
    eq('signed with another token', false, inx_authenticated($s));

    $_COOKIE['imagenext_admin'] = inx_cookie_value($s, $exp);
    $csrf = inx_csrf($s);
    $_COOKIE['imagenext_admin'] = inx_cookie_value($s, $exp + 1);
    check('the CSRF token follows the cookie', inx_csrf($s) !== $csrf);

    $_POST = ['csrf' => 'wrong', 'action' => 'run'];
    ob_start();
    inx_action($s, '/imagenext/imagenext.php', 'run');
    eq('an action with a wrong CSRF token is refused', '{"error":"forbidden"}', ob_get_clean());
    $_POST = ['csrf' => inx_csrf($s)];
    ob_start();
    $GLOBALS['inx_exec'] = function () {
        return true;
    };
    inx_action($s, '/imagenext/imagenext.php', 'delete-everything');
    $out = ob_get_clean();
    check('a right CSRF token passes it (then: no binary, or an unknown action)', strpos($out, 'forbidden') === false, $out);

    // A .state every account can write is reported (D-13).
    if (DIRECTORY_SEPARATOR === '/') {
        inx_mkdir_state($s['state_dir']);
        chmod($s['state_dir'], 0777);
        $facts = [];
        $rows = inx_checks($s, '/imagenext/imagenext.php', $facts);
        $bad = array_filter($rows, function ($r) {
            return $r[0] === 'bad' && strpos($r[2], '0777') !== false;
        });
        check('a world-writable .state is reported', count($bad) === 1, json_encode($rows));
        chmod($s['state_dir'], 02770);
        $rows = inx_checks($s, '/imagenext/imagenext.php', $facts);
        check('and not once fixed', !array_filter($rows, function ($r) {
            return strpos($r[2], '0777') !== false && $r[0] === 'bad';
        }));
    }

    // Ten failures in ten minutes from one client: even its right token waits; other clients do not.
    $f = $s['state_dir'] . '/login-failures';
    inx_mkdir_state($s['state_dir']);
    $_SERVER['REMOTE_ADDR'] = '203.0.113.9';
    $guesser = inx_client_key();
    file_put_contents($f, implode("\n", array_fill(0, 10, $guesser . ' ' . (1800000000 - 60))) . "\n");
    $_POST = ['token' => TOKEN];
    ob_start();
    inx_login($s, '/imagenext/imagenext.php', 'setup');
    $out = ob_get_clean();
    check('locked out', strpos($out, inx_t('login_wait')) !== false);
    $_SERVER['REMOTE_ADDR'] = '198.51.100.7';
    ob_start();
    @inx_login($s, '/imagenext/imagenext.php', 'setup');
    $out = ob_get_clean();
    check('another client is not locked out, and the guesser\'s failures stay', strpos($out, inx_t('login_wait')) === false && count(inx_login_failures($f)) === 10, $out);
    $_SERVER['REMOTE_ADDR'] = '2001:db8:1:2::5';
    $a = inx_client_key();
    $_SERVER['REMOTE_ADDR'] = '2001:db8:1:2:ffff::9';
    check('an IPv6 client counts by its /64', $a === inx_client_key());
    $_SERVER['REMOTE_ADDR'] = '203.0.113.9';
    $GLOBALS['inx_now'] = 1800000000 + 600;
    ob_start();
    @inx_login($s, '/imagenext/imagenext.php', 'setup');
    $out = ob_get_clean();
    check('old failures expire; the right token logs in and clears them', strpos($out, inx_t('login_wait')) === false && !is_file($f), $out);
});

group('whole requests (child process)', function () {
    $GLOBALS['inx_now'] = null;
    list($dir, $root) = site(['short_cache' => '5s', 'long_cache' => '1d']);
    $T = 1700000000;
    $req = function ($path, array $server = []) use ($dir) {
        $spec = json_encode(['dir' => $dir, 'path' => $path, 'server' => $server]);
        $p = proc_open([PHP_BINARY, __DIR__ . '/request.php', $spec], [1 => ['pipe', 'w'], 2 => ['pipe', 'w']], $pipes);
        $out = stream_get_contents($pipes[1]);
        $err = stream_get_contents($pipes[2]);
        $code = proc_close($p);
        $j = json_decode($out, true);
        return is_array($j) ? $j : ['body' => null, 'calls' => [], 'raw' => $out . $err, 'code' => $code];
    };
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp']);
    eq('first request: the original', str_repeat('J', 100), $r['body']);
    eq('... and imagenext-batch convert for it afterwards (or spawn_failed without a binary)', true, is_file("$dir/.state/effective.toml"));
    inx_binary($dir, $platform);
    put("$dir/bin/$platform/imagenext-batch", "#!/bin/sh\n", time());
    chmod("$dir/bin/$platform/imagenext-batch", 0755);
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp']);
    eq('the conversion is started after the response, the path on standard input', [['spawn', 'convert', '--stdin', "img/a.jpg\n"]], array_map(function ($c) {
        return [$c[0], $c[1][1], end($c[1]), isset($c[2]) ? $c[2] : null];
    }, $r['calls']));

    put("$dir/cache/img/a.jpg.webp", 'WEBP', $T);
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp']);
    eq('a current variant', ['WEBP', []], [$r['body'], $r['calls']]);
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp', 'HTTP_RANGE' => 'bytes=1-2']);
    eq('a range of the variant', 'EB', $r['body']);
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => '*/*']);
    eq('no WebP support: the original, nothing started', [str_repeat('J', 100), []], [$r['body'], $r['calls']]);
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp', 'REQUEST_METHOD' => 'HEAD']);
    eq('HEAD: no body', '', $r['body']);

    // Replaced under the same name: the old variant is not sent.
    put("$root/img/a.jpg", str_repeat('K', 10), $T + 60);
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp']);
    eq('a replaced original: sent, and converted again', [str_repeat('K', 10), 1], [$r['body'], count($r['calls'])]);

    $r = $req('/img/../img/a.jpg');
    eq('traversal: 400', "Bad request\n", $r['body']);
    $r = $req('/img/missing.jpg');
    eq('missing: 404', "Not found\n", $r['body']);
    mkdir("$root/img/dir.jpg");
    $r = $req('/img/dir.jpg');
    eq('a directory named like an image: 404', "Not found\n", $r['body']);
    put("$root/img/.secret.jpg", 'S', $T);
    $r = $req('/img/.secret.jpg', ['HTTP_ACCEPT' => 'image/webp']);
    eq('a dot file is sent as it is, never converted', ['S', []], [$r['body'], $r['calls']]);
    // Whatever route reaches imagenext.php, it sends images only (never a script's source).
    put("$root/wp-config.php", '<?php secret', $T);
    $r = $req('/wp-config.php');
    eq('not an image: 404, the file is not sent', "Not found\n", $r['body']);
    $r = $req('/imagenext/config.php');
    eq('... nor config.php', "Not found\n", $r['body']);

    // A broken config.php never breaks the site: a parse error (caught) and a compile error (stops PHP).
    $good = file_get_contents("$dir/config.php");
    file_put_contents("$dir/config.php", "<?php return [,];");
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp']);
    eq('config.php stops PHP: the original all the same', [str_repeat('K', 10), []], [$r['body'], $r['calls']]);
    check('... and config.error logged with the message', strpos((string) @file_get_contents("$dir/.state/log/imagenext.log"), 'empty array elements') !== false);
    $r = $req('/img/missing.jpg');
    eq('... a missing image: 404', "Not found\n", $r['body']);
    $r = $req('/wp-config.php');
    eq('... not an image: 404', "Not found\n", $r['body']);
    file_put_contents("$dir/config.php", "<?php function inx_main() {} return [];");
    $r = $req('/imagenext/imagenext.php?setup');
    check('... ?setup shows the error', strpos((string) $r['body'], 'Cannot redeclare') !== false, (string) $r['body']);
    file_put_contents("$dir/config.php", "<?php return [");
    $r = $req('/img/a.jpg', ['HTTP_ACCEPT' => 'image/webp']);
    eq('broken config.php: the original, nothing started', [str_repeat('K', 10), []], [$r['body'], $r['calls']]);
    check('... and config.error logged', strpos((string) @file_get_contents("$dir/.state/log/imagenext.log"), 'config.error') !== false);

    // The script itself: the installed message, not an image.
    $r = $req('/imagenext/imagenext.php');
    check('the script URL itself', strpos((string) $r['body'], 'is installed') !== false, (string) $r['body']);
    $r = $req('/imagenext/%69magenext.php');
    check('the script URL, encoded', strpos((string) $r['body'], 'is installed') !== false, (string) $r['body']);
});

group('settings changed: requests rebuild (child process)', function () {
    list($dir, $root) = site(['policy' => 'webp']);
    inx_binary($dir, $platform);
    put("$dir/bin/$platform/imagenext-batch", "#!/bin/sh\n", time());
    chmod("$dir/bin/$platform/imagenext-batch", 0755);
    $T = 1700000000;
    put("$dir/cache/img/a.jpg.webp", 'WEBP', $T);
    $s = inx_settings($dir);
    inx_write_effective($s);
    // The cache was built before effective.toml changed.
    put("$dir/.state/settings", "layout = 3\ncache_dir = $dir/cache\n", time() - 100);
    touch("$dir/.state/effective.toml", time());
    $spec = json_encode(['dir' => $dir, 'path' => '/img/a.jpg', 'server' => ['HTTP_ACCEPT' => 'image/webp'], 'status' => '{"reset_needed": true}']);
    $p = proc_open([PHP_BINARY, __DIR__ . '/request.php', $spec], [1 => ['pipe', 'w']], $pipes);
    $r = json_decode(stream_get_contents($pipes[1]), true);
    proc_close($p);
    eq('unchecked settings: the original (no old variant), then status and the rebuild job', [str_repeat('J', 100), ['run', 'spawn']], [$r['body'], array_map(function ($c) {
        return $c[0];
    }, $r['calls'])]);
});

group('rules above the block', function () {
    $s = settings();
    $block = inx_htaccess_block($s, '/imagenext/imagenext.php');
    $hotlink = "RewriteEngine On\nRewriteCond %{HTTP_REFERER} !^$\nRewriteCond %{HTTP_REFERER} !^https?://(www\\.)?example\\.com/ [NC]\nRewriteRule \\.(jpg|jpeg|png|gif)$ - [NC,F,L]\n";
    foreach ([
        'nothing above' => ['', 'ok'],
        'hotlink protection ([F]) above' => [$hotlink, 'ok'],
        'gone ([G]) above' => ["RewriteRule ^old/ - [G]\n", 'ok'],
        'a CMS rule above' => ["RewriteRule ^index\\.php$ - [L]\n", 'below'],
        'a redirect above' => ["RewriteRule ^a\\.jpg$ /b.jpg [R=301,L]\n", 'below'],
        'a condition left for the block' => ["RewriteCond %{HTTP_REFERER} !example\n", 'below'],
        'a hotlink rule and then a rewrite' => [$hotlink . "RewriteRule ^x$ /y [L]\n", 'below'],
    ] as $name => $case) {
        file_put_contents($s['root'] . '/.htaccess', $case[0] . $block . "\n# WordPress rules\nRewriteRule . /index.php [L]\n");
        eq($name, $case[1], inx_htaccess_state($s, $block)[0]);
    }
});

group('arguments for sh, byte for byte', function () {
    $old = setlocale(LC_CTYPE, 0);
    setlocale(LC_CTYPE, 'C');
    foreach (["img/日本語の写真.jpg", "it's here.jpg", "a b\$c`d\"e\\f.png", "\xff\xfe.gif"] as $arg) {
        eq('quoted and read back by sh: ' . bin2hex($arg), $arg, shell_exec('printf %s ' . inx_sh_quote($arg)));
    }
    setlocale(LC_CTYPE, $old);
});

echo "\n{$GLOBALS['T']['pass']} passed, {$GLOBALS['T']['fail']} failed (PHP " . PHP_VERSION . ")\n";
exit($GLOBALS['T']['fail'] ? 1 : 0);
