<?php
/*
 * image/next for PHP (imagenext-php) - https://imagenext.net/
 *
 * Request path: the site's .htaccess block sends image requests here: every existing image (`serve` = php, the
 * default), or only those whose variant is missing (`serve` = direct, where Apache serves existing variants itself).
 * This script compares the original's mtime with the variants' and marks', sends the variant if one is current,
 * otherwise the original (short cache), and after the response starts the bundled `imagenext-batch convert` for that
 * image. So an original replaced under the same name is picked up on its next request. It never decodes or encodes
 * images itself. The hot path reads config.php (OPcache) and stats the original, the variants and effective.toml.
 *
 *   imagenext.php?setup    token login, host checks, the .htaccess block, "Convert now"
 *   imagenext.php?status   counts, free space, the last log lines
 *
 * Settings: config.php (a PHP array). They are written to .state/effective.toml for the converter whenever they
 * differ. Supports PHP 7.4 to 8.4 with no extension beyond the defaults. MIT License.
 */

const INX_VERSION = '1.0.3-dev';
const INX_LAYOUT = '3';
const INX_STALE_AFTER = 300;   // seconds: a slot lock not refreshed for this long is stale
const INX_FOLD_WINDOW = 60;    // identical warn/error events are logged once per minute
const INX_RUN_SLICE = '20s';   // "Convert now": one slice of imagenext-batch run

// Every setting imagenext-php reads, with its type (crates/imagenext-core/src/config.rs KEYS).
const INX_KEYS = [
    'root' => 'path', 'cache_dir' => 'path', 'state_dir' => 'path',
    'policy' => 'text', 'min_saving' => 'float', 'extensions' => 'list', 'exclude' => 'list', 'icc' => 'text',
    'max_pixels' => 'int', 'max_frames' => 'int', 'min_size' => 'size', 'max_size' => 'size', 'compare_inode' => 'bool',
    'records' => 'text', 'records_map_size_mb' => 'int', 'records_max_readers' => 'int',
    'short_cache' => 'duration', 'long_cache' => 'duration', 'jobs' => 'int', 'min_free' => 'size',
    'debug_header' => 'bool', 'group' => 'text', 'file_mode' => 'mode', 'dir_mode' => 'mode',
    'admin_token_sha256' => 'text', 'background' => 'text', 'serve' => 'text',
    'webp' => ['quality' => 'float', 'lossless_png' => 'bool'],
    'avif' => ['preset' => 'text', 'quality' => 'int', 'threads' => 'int'],
    'log' => ['level' => 'text', 'format' => 'text', 'file' => 'path', 'max_size_mb' => 'int', 'keep' => 'int'],
];
// Keys of the other forms: an error with a hint, as in the core.
const INX_OTHER_KEYS = [
    'inventory' => 'imagenext-watch', 'settle' => 'imagenext-watch',
    'listen' => 'imagenext-server', 'origin' => 'imagenext-server', 'origin_host' => 'imagenext-server',
    'origin_timeout' => 'imagenext-server', 'error_cache' => 'imagenext-server', 'revalidate' => 'imagenext-server',
];
const INX_INPUT_EXTENSIONS = ['jpg', 'jpeg', 'jpe', 'jfif', 'png', 'gif'];
const INX_MIME = ['webp' => 'image/webp', 'avif' => 'image/avif'];
const INX_LEVELS = ['error' => 0, 'warn' => 1, 'info' => 2, 'debug' => 3];

// php/tests/unit.php defines INX_TEST, loads this file and calls the functions itself.
if (!defined('INX_TEST')) {
    inx_main();
}

// ---------------------------------------------------------------------------------------------------------------
// Entry

function inx_main()
{
    $dir = __DIR__;
    $script = inx_script_name();
    $uri = isset($_SERVER['REQUEST_URI']) ? (string) $_SERVER['REQUEST_URI'] : '';
    $path = (string) parse_url('http://x' . (strpos($uri, '/') === 0 ? $uri : '/' . $uri), PHP_URL_PATH);
    $direct = rawurldecode($path) === $script || $path === $script;
    if ($direct) {
        if (isset($_GET['setup'])) {
            inx_admin('setup');
        } elseif (isset($_GET['status'])) {
            inx_admin('status');
        } else {
            inx_plain(200, "image/next for PHP " . INX_VERSION . " is installed.\nOpen " . $script . "?setup to set it up.\n");
        }
        return;
    }
    inx_request($dir, $script, $path);
}

/** The time in seconds. Tests set $GLOBALS['inx_now'] instead of sleeping. */
function inx_now()
{
    return isset($GLOBALS['inx_now']) ? (int) $GLOBALS['inx_now'] : time();
}

/**
 * Tests set $GLOBALS['inx_exec'] to a callable($kind, array $args) that stands in for starting programs:
 * 'spawn' (inx_spawn, returns bool) and 'run' (inx_run, returns [code, stdout, stderr]). Unset in production.
 */
function inx_exec_hook()
{
    return isset($GLOBALS['inx_exec']) && is_callable($GLOBALS['inx_exec']) ? $GLOBALS['inx_exec'] : null;
}

function inx_script_name()
{
    $s = isset($_SERVER['SCRIPT_NAME']) ? (string) $_SERVER['SCRIPT_NAME'] : '';
    if ($s === '' || substr($s, -14) !== '/imagenext.php') {
        $s = isset($_SERVER['PHP_SELF']) ? (string) $_SERVER['PHP_SELF'] : '/imagenext/imagenext.php';
    }
    return $s;
}

// ---------------------------------------------------------------------------------------------------------------
// Settings

/**
 * Loads config.php and resolves the settings. Returns ['ok' => bool, 'errors' => [...], ...settings].
 * $onFatal(string $message): called from a shutdown function when config.php stops PHP with an error that cannot be
 * caught (a compile error such as `[,]` or a redeclared function), so the caller can still answer.
 */
function inx_settings($dir, $onFatal = null)
{
    $errors = [];
    $raw = [];
    $file = $dir . '/config.php';
    if (!is_file($file)) {
        $errors[] = 'imagenext/config.php is missing: upload it again from the zip';
    } else {
        // Without this the opcode cache may keep an edited config.php for opcache.revalidate_freq seconds.
        if (function_exists('opcache_invalidate')) {
            @opcache_invalidate($file, false);
        }
        $level = ob_get_level();
        ob_start();
        $GLOBALS['inx_config_fatal'] = [$file, $onFatal, $level];
        static $registered = false;
        if (!$registered) {
            $registered = true;
            register_shutdown_function('inx_config_fatal');
        }
        try {
            $raw = (static function ($f) {
                return include $f;
            })($file);
            $GLOBALS['inx_config_fatal'] = null;
        } catch (\Throwable $e) {
            $GLOBALS['inx_config_fatal'] = null;
            $errors[] = 'config.php: ' . $e->getMessage() . ' (line ' . $e->getLine() . ')';
            $raw = [];
        }
        $out = '';
        while (ob_get_level() > $level) {
            $out .= ob_get_clean();
        }
        if ($out !== '' && !$errors) {
            $errors[] = 'config.php: it printed text (' . strlen($out) . ' bytes; a BOM or text before <?php?). Save it as UTF-8 without BOM';
        }
        if (!$errors && !is_array($raw)) {
            $errors[] = 'config.php must return an array: return [ ... ];';
            $raw = [];
        }
    }
    $loaded = !$errors;
    $s = inx_resolve($dir, is_array($raw) ? $raw : [], $errors);
    $s['errors'] = $errors;
    $s['loaded'] = $loaded;
    $s['ok'] = !$errors;
    return $s;
}

/** Shutdown function: config.php ended PHP with a fatal error while it was being included. */
function inx_config_fatal()
{
    $c = isset($GLOBALS['inx_config_fatal']) ? $GLOBALS['inx_config_fatal'] : null;
    $e = error_get_last();
    if ($c === null || $e === null || !($e['type'] & (E_ERROR | E_PARSE | E_CORE_ERROR | E_COMPILE_ERROR))) {
        return;
    }
    $GLOBALS['inx_config_fatal'] = null;
    // Drop what config.php and the error printed; nothing was sent yet.
    while (ob_get_level() > $c[2] && @ob_end_clean()) {
    }
    if (is_callable($c[1])) {
        $line = $e['file'] === $c[0] ? ' (line ' . $e['line'] . ')' : '';
        ($c[1])('config.php: ' . $e['message'] . $line);
    }
}

function inx_resolve($dir, array $raw, array &$errors)
{
    $user = [];
    foreach ($raw as $key => $value) {
        $key = (string) $key;
        if (isset(INX_OTHER_KEYS[$key])) {
            $errors[] = "`$key` is a setting of " . INX_OTHER_KEYS[$key] . '; php does not read it (remove it)';
            continue;
        }
        if (!array_key_exists($key, INX_KEYS)) {
            $errors[] = "unknown setting `$key`";
            continue;
        }
        $kind = INX_KEYS[$key];
        if (is_array($kind)) {
            if (!is_array($value) || ($value && array_keys($value) === range(0, count($value) - 1))) {
                $errors[] = "`$key` must be an array of settings, e.g. '$key' => [" . "'" . array_keys($kind)[0] . "' => ...]";
                continue;
            }
            foreach ($value as $sub => $v) {
                $sub = (string) $sub;
                if (!isset($kind[$sub])) {
                    $errors[] = "unknown setting `$key.$sub`";
                    continue;
                }
                $ok = inx_check_type("$key.$sub", $kind[$sub], $v, $errors);
                if ($ok) {
                    $user[$key][$sub] = $v;
                }
            }
            continue;
        }
        if (inx_check_type($key, $kind, $value, $errors)) {
            $user[$key] = $value;
        }
    }

    $base = $dir;
    $root = isset($user['root']) ? inx_abs($user['root'], $base) : inx_normalize(dirname($base));
    $cache = isset($user['cache_dir']) ? inx_abs($user['cache_dir'], $base) : $base . '/cache';
    $state = isset($user['state_dir']) ? inx_abs($user['state_dir'], $base) : $base . '/.state';
    $g = function ($group, $key, $default) use ($user) {
        return isset($user[$group][$key]) ? $user[$group][$key] : $default;
    };
    $v = function ($key, $default) use ($user) {
        return array_key_exists($key, $user) ? $user[$key] : $default;
    };

    $policy = $v('policy', 'webp');
    if (!in_array($policy, ['webp', 'avif', 'smallest'], true)) {
        $errors[] = "policy must be webp, avif or smallest, got '$policy'";
        $policy = 'webp';
    }
    $minSaving = (float) $v('min_saving', 0.05);
    if ($minSaving < 0 || $minSaving >= 1) {
        $errors[] = "min_saving must be in [0, 1), got $minSaving";
    }
    $ext = $v('extensions', ['jpg', 'jpeg', 'png', 'gif']);
    if (!$ext) {
        $errors[] = 'extensions is empty';
    }
    foreach ($ext as $e) {
        if (!in_array(strtolower($e), INX_INPUT_EXTENSIONS, true)) {
            $errors[] = "extensions: $e is not a supported input (jpg, jpeg, jpe, jfif, png, gif)";
        }
    }
    $exclude = $v('exclude', []);
    $excludeRe = [];
    foreach ($exclude as $glob) {
        $re = inx_glob_regex($glob);
        if ($re === null) {
            $errors[] = "exclude '$glob': not a valid glob";
        } else {
            $excludeRe[] = $re;
        }
    }
    foreach (['icc' => ['keep', 'convert-to-srgb'], 'records' => ['auto', 'off'], 'background' => ['auto', 'off'], 'serve' => ['php', 'direct']] as $k => $choices) {
        if (isset($user[$k]) && !in_array($user[$k], $choices, true)) {
            $errors[] = "$k must be " . implode(' or ', $choices) . ", got '{$user[$k]}'";
        }
    }
    $q = $g('webp', 'quality', 80);
    if ($q < 0 || $q > 100) {
        $errors[] = "webp.quality must be 0..=100, got $q";
    }
    $q = $g('avif', 'quality', 60);
    if ($q < 0 || $q > 100) {
        $errors[] = "avif.quality must be 0..=100, got $q";
    }
    $preset = $g('avif', 'preset', 'balanced');
    if (!in_array($preset, ['balanced', 'compact', 'fast'], true)) {
        $errors[] = "avif.preset must be balanced, compact or fast, got '$preset'";
    }
    $t = $g('avif', 'threads', 0);
    if ($t < 0 || $t > 256) {
        $errors[] = 'avif.threads must be 0..=256 (0 = preset default)';
    }
    foreach (['max_pixels', 'max_frames', 'jobs', 'records_map_size_mb', 'records_max_readers'] as $k) {
        if (isset($user[$k]) && $user[$k] < 1) {
            $errors[] = "$k must be at least 1";
        }
    }
    $level = $g('log', 'level', 'info');
    if (!isset(INX_LEVELS[$level])) {
        $errors[] = "log.level must be error, warn, info or debug, got '$level'";
        $level = 'info';
    }
    $format = $g('log', 'format', 'text');
    if (!in_array($format, ['text', 'json'], true)) {
        $errors[] = "log.format must be text or json, got '$format'";
        $format = 'text';
    }
    $maxMb = $g('log', 'max_size_mb', 10);
    if ($maxMb < 1) {
        $errors[] = 'log.max_size_mb must be at least 1';
        $maxMb = 10;
    }
    $keep = max(0, (int) $g('log', 'keep', 5));
    $logFile = $g('log', 'file', '');
    $logFile = $logFile === '' ? $state . '/log/imagenext.log' : inx_abs($logFile, $base);

    $short = isset($user['short_cache']) ? inx_parse_duration($user['short_cache'], 'short_cache', $errors) : null;
    $long = isset($user['long_cache']) ? inx_parse_duration($user['long_cache'], 'long_cache', $errors) : null;
    $minFree = isset($user['min_free']) ? inx_parse_size($user['min_free'], $errors) : 1024 * 1024 * 1024;
    $fileMode = isset($user['file_mode']) ? inx_parse_mode($user['file_mode'], 'file_mode', 0600, $errors) : 0644;
    $dirMode = isset($user['dir_mode']) ? inx_parse_mode($user['dir_mode'], 'dir_mode', 0700, $errors) : 0755;
    if (isset($user['group']) && trim($user['group']) === '') {
        $errors[] = 'group is empty (remove it to inherit)';
    }
    if (isset($user['compare_inode'], $user['records'])) {
        // nothing: both valid together
    }

    foreach ([['cache_dir', $cache], ['state_dir', $state]] as $p) {
        if ($p[1] === $root || inx_inside($root, $p[1])) {
            $errors[] = "{$p[0]} ({$p[1]}) must not be root or one of its parents";
        }
    }
    if ($state === $cache || inx_inside($state, $cache) || inx_inside($cache, $state)) {
        $errors[] = "state_dir ($state) and cache_dir ($cache) must be separate directories, neither inside the other";
    }

    $token = isset($user['admin_token_sha256']) ? strtolower(trim($user['admin_token_sha256'])) : '';
    $tokenOk = (bool) preg_match('/^[0-9a-f]{64}$/', $token);
    if (!$tokenOk) {
        $errors[] = $token === ''
            ? '`admin_token_sha256` is required: open ?setup, which suggests a token and this line'
            : '`admin_token_sha256` must be 64 hexadecimal characters (a SHA-256)';
    }

    return [
        'dir' => $dir,
        'user' => $user,
        'root' => $root,
        'cache_dir' => $cache,
        'state_dir' => $state,
        'policy' => $policy,
        'formats' => $policy === 'webp' ? ['webp'] : ($policy === 'avif' ? ['avif'] : ['avif', 'webp']),
        'extensions' => array_map('strtolower', $ext),
        'exclude' => $exclude,
        'exclude_re' => $excludeRe,
        'short_cache' => $short,
        'long_cache' => $long,
        'jobs' => max(1, (int) $v('jobs', 1)),
        'min_free' => $minFree,
        'debug_header' => (bool) $v('debug_header', false),
        'background' => $v('background', 'auto'),
        'serve' => in_array($v('serve', 'php'), ['php', 'direct'], true) ? $v('serve', 'php') : 'php',
        'file_mode' => $fileMode,
        'dir_mode' => $dirMode,
        'token' => $tokenOk ? $token : '',
        'log' => ['level' => $level, 'format' => $format, 'file' => $logFile, 'max' => (int) $maxMb * 1048576, 'keep' => $keep],
    ];
}

function inx_check_type($key, $kind, $value, array &$errors)
{
    $ok = true;
    switch ($kind) {
        case 'text':
        case 'path':
        case 'size':
        case 'mode':
            $ok = is_string($value);
            $want = $kind === 'mode' ? "an octal string such as '0644'" : 'a string';
            break;
        case 'float':
            $ok = is_int($value) || is_float($value);
            $want = 'a number';
            break;
        case 'int':
            $ok = is_int($value) && $value >= 0;
            $want = 'a whole number';
            break;
        case 'bool':
            $ok = is_bool($value);
            $want = 'true or false';
            break;
        case 'duration':
            $ok = is_string($value) || (is_int($value) && $value >= 0);
            $want = "a duration such as '5s', '1d' or a number of seconds";
            break;
        case 'list':
            $ok = is_array($value) && (!$value || (array_keys($value) === range(0, count($value) - 1)
                && count(array_filter($value, 'is_string')) === count($value)));
            $want = "a list of strings, e.g. ['a/**', 'b/**']";
            break;
        default:
            $want = '?';
    }
    if (!$ok) {
        $errors[] = "$key must be $want, got " . inx_describe($value);
    }
    return $ok;
}

function inx_describe($v)
{
    if (is_string($v)) {
        return "'" . $v . "'";
    }
    if (is_bool($v)) {
        return $v ? 'true' : 'false';
    }
    if (is_array($v)) {
        return 'an array';
    }
    return var_export($v, true);
}

function inx_parse_duration($v, $key, array &$errors)
{
    $s = trim((string) $v);
    if ($s !== '' && ctype_digit($s)) {
        return (int) $s;
    }
    if (!preg_match('/^(?:(\d+)d)?(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$/', $s, $m) || $s === '') {
        $errors[] = "$key: '$s' is not a duration (use e.g. 30s, 5m, 2h, 1d or 1h30m)";
        return null;
    }
    $m = array_pad($m, 5, '');
    return (int) $m[1] * 86400 + (int) $m[2] * 3600 + (int) $m[3] * 60 + (int) $m[4];
}

function inx_parse_size($v, array &$errors)
{
    $s = trim((string) $v);
    if ($s === '0') {
        return 0;
    }
    if (!preg_match('/^(\d+)(KB|MB|GB)$/i', $s, $m)) {
        $errors[] = "min_free: '$s' is not a size (use e.g. 500MB or 1GB; '0' disables)";
        return 1024 * 1024 * 1024;
    }
    $mult = ['KB' => 1024, 'MB' => 1048576, 'GB' => 1073741824][strtoupper($m[2])];
    return (int) $m[1] * $mult;
}

function inx_parse_mode($v, $key, $need, array &$errors)
{
    $s = trim((string) $v);
    if ($s === '' || strlen($s) > 5 || !preg_match('/^[0-7]+$/', $s) || octdec($s) > 0777) {
        $errors[] = "$key: '$s' is not a mode (write it as an octal string such as '0644')";
        return $need === 0600 ? 0644 : 0755;
    }
    $m = octdec($s);
    if (($m & $need) !== $need) {
        $errors[] = "$key $s must give the owner " . ($need === 0600 ? 'read and write (0600 at least)' : 'rwx (0700 at least)');
    }
    return $m;
}

/** A glob (globset defaults: `*` also matches `/`) as a PCRE, or null. */
function inx_glob_regex($glob)
{
    if (!is_string($glob) || $glob === '') {
        return null;
    }
    $re = '';
    $n = strlen($glob);
    $depth = 0;
    for ($i = 0; $i < $n; $i++) {
        $c = $glob[$i];
        if ($c === '*') {
            if ($i + 1 < $n && $glob[$i + 1] === '*') {
                $i++;
                if ($i + 1 < $n && $glob[$i + 1] === '/') {
                    $i++;
                    $re .= '(?:.*/)?';
                } else {
                    $re .= '.*';
                }
            } else {
                $re .= '.*';
            }
        } elseif ($c === '?') {
            $re .= '.';
        } elseif ($c === '[') {
            $j = strpos($glob, ']', $i + 1);
            if ($j === false) {
                return null;
            }
            $cls = substr($glob, $i + 1, $j - $i - 1);
            if ($cls !== '' && $cls[0] === '!') {
                $cls = '^' . substr($cls, 1);
            }
            $re .= '[' . str_replace(['\\', '/'], ['\\\\', '\\/'], $cls) . ']';
            $i = $j;
        } elseif ($c === '{') {
            $depth++;
            $re .= '(?:';
        } elseif ($c === '}' && $depth > 0) {
            $depth--;
            $re .= ')';
        } elseif ($c === ',' && $depth > 0) {
            $re .= '|';
        } else {
            $re .= preg_quote($c, '#');
        }
    }
    if ($depth !== 0) {
        return null;
    }
    $re = '#^' . $re . '$#';
    return @preg_match($re, '') === false ? null : $re;
}

function inx_normalize($p)
{
    $abs = strpos($p, '/') === 0;
    $out = [];
    foreach (explode('/', $p) as $seg) {
        if ($seg === '' || $seg === '.') {
            continue;
        }
        if ($seg === '..') {
            if ($out && end($out) !== '..') {
                array_pop($out);
            } elseif (!$abs) {
                $out[] = '..';
            }
            continue;
        }
        $out[] = $seg;
    }
    return ($abs ? '/' : '') . implode('/', $out);
}

function inx_abs($p, $base)
{
    return inx_normalize(strpos($p, '/') === 0 ? $p : $base . '/' . $p);
}

/** True when $child lies strictly inside $parent. */
function inx_inside($child, $parent)
{
    $parent = rtrim($parent, '/');
    return $parent === '' ? $child !== '/' : strpos($child, $parent . '/') === 0;
}

// ---------------------------------------------------------------------------------------------------------------
// effective.toml

function inx_toml_string($s)
{
    return '"' . strtr((string) $s, ['\\' => '\\\\', '"' => '\\"', "\n" => '\\n', "\r" => '\\r', "\t" => '\\t']) . '"';
}

function inx_toml_value($kind, $v)
{
    switch ($kind) {
        case 'bool':
            return $v ? 'true' : 'false';
        case 'int':
            return (string) (int) $v;
        case 'float':
            $s = is_int($v) ? $v . '.0' : var_export((float) $v, true);
            return strpos($s, '.') === false && stripos($s, 'e') === false ? $s . '.0' : $s;
        case 'duration':
            return is_int($v) ? (string) $v : inx_toml_string($v);
        case 'list':
            return '[' . implode(', ', array_map('inx_toml_string', $v)) . ']';
        default:
            return inx_toml_string($v);
    }
}

function inx_site_name($root)
{
    $s = trim(str_replace(['/', '\\', ':'], '-', $root), '-');
    return $s === '' ? 'root' : $s;
}

/** The text of .state/effective.toml for these settings. */
function inx_effective_text(array $s)
{
    $u = $s['user'];
    $lines = [
        '# The settings in effect for php on ' . inx_site_name($s['root']) . ', from imagenext/config.php.',
        '# Written by imagenext.php; do not edit (change config.php instead).',
        '# imagenext-batch can maintain this cache with: imagenext-batch run --config <this file>',
        '',
        'form = "php"',
        'root = ' . inx_toml_string($s['root']),
        'cache_dir = ' . inx_toml_string($s['cache_dir']),
        'state_dir = ' . inx_toml_string($s['state_dir']),
    ];
    foreach (INX_KEYS as $key => $kind) {
        if ($key === 'serve') {
            // Always written, so the file shows the mode in effect.
            $lines[] = 'serve = ' . inx_toml_string($s['serve']);
            continue;
        }
        // admin_token_sha256 stays in config.php (executed, never served): the converter does not need it, and the
        // hash signs the admin cookie, so a copy in the state directory would be as good as the token.
        if (is_array($kind) || in_array($key, ['root', 'cache_dir', 'state_dir', 'admin_token_sha256'], true) || !array_key_exists($key, $u)) {
            continue;
        }
        $lines[] = $key . ' = ' . inx_toml_value($kind, $u[$key]);
    }
    foreach (['webp', 'avif', 'log'] as $group) {
        $sub = isset($u[$group]) ? $u[$group] : [];
        if ($group === 'log') {
            // The converter logs to PHP's log file unless config.php names another.
            $sub['file'] = $s['log']['file'];
        }
        if (!$sub) {
            continue;
        }
        $lines[] = '';
        $lines[] = '[' . $group . ']';
        foreach (INX_KEYS[$group] as $k => $kind) {
            if (array_key_exists($k, $sub)) {
                $lines[] = $k . ' = ' . inx_toml_value($kind, $sub[$k]);
            }
        }
    }
    return implode("\n", $lines) . "\n";
}

/** Writes effective.toml when it differs. Returns true (written), false (unchanged) or a string (error). */
function inx_write_effective(array $s)
{
    $text = inx_effective_text($s);
    $path = $s['state_dir'] . '/effective.toml';
    if (@file_get_contents($path) === $text) {
        return false;
    }
    if (!inx_mkdir_state($s['state_dir'])) {
        return 'cannot create ' . $s['state_dir'];
    }
    $tmp = $path . '.tmp' . getmypid();
    if (@file_put_contents($tmp, $text) === false) {
        return 'cannot write ' . $path;
    }
    @chmod($tmp, 0660);
    if (!@rename($tmp, $path)) {
        @unlink($tmp);
        return 'cannot write ' . $path;
    }
    return true;
}

/**
 * The request path's check: rewrites effective.toml only when config.php or imagenext.php is newer than it (two or
 * three stats instead of reading it on every image request). An unchanged file is touched so the check settles.
 */
function inx_sync_effective(array $s, &$mtime = null)
{
    $path = $s['state_dir'] . '/effective.toml';
    $e = @filemtime($path);
    if ($e !== false && $e > (int) @filemtime($s['dir'] . '/config.php') && $e > (int) @filemtime(__FILE__)) {
        $mtime = $e;
        return false;
    }
    $w = inx_write_effective($s);
    if ($w === false) {
        @touch($path);
    }
    clearstatcache(true, $path);
    $mtime = @filemtime($path);
    return $w;
}

function inx_mkdir_state($dir)
{
    if (is_dir($dir)) {
        return true;
    }
    if (!@mkdir($dir, 0770, true) && !is_dir($dir)) {
        return false;
    }
    @chmod($dir, 02770);
    return true;
}

// ---------------------------------------------------------------------------------------------------------------
// Logging (.state/log/imagenext.log, rotated here: no logrotate on shared hosting)

function inx_log(array $s, $level, $event, array $fields = [], $text = null)
{
    $cfg = $s['log'];
    if (INX_LEVELS[$level] > INX_LEVELS[$cfg['level']]) {
        return;
    }
    // Fold identical warn/error events that carry an error: once per minute, with a count.
    if (INX_LEVELS[$level] <= 1 && isset($fields['error'])) {
        $repeated = inx_fold($s, $event . '|' . (isset($fields['path']) ? $fields['path'] : '') . '|' . $fields['error']);
        if ($repeated === null) {
            return;
        }
        if ($repeated > 0) {
            $fields['repeated'] = $repeated;
        }
    }
    $ts = gmdate('Y-m-d\TH:i:s\Z');
    if ($cfg['format'] === 'json') {
        $line = json_encode(['ts' => $ts, 'level' => $level, 'event' => $event, 'form' => 'php'] + $fields, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
    } else {
        $body = [];
        if (isset($fields['path'])) {
            $body[] = $fields['path'];
        }
        foreach ($fields as $k => $v) {
            if ($k === 'path') {
                continue;
            }
            $v = is_bool($v) ? ($v ? 'true' : 'false') : (string) $v;
            if ($v === '' || strpbrk($v, ' "=') !== false) {
                $v = json_encode($v, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
            }
            $body[] = "$k=$v";
        }
        $line = inx_log_clean(rtrim(sprintf('%s %-5s %-13s %s', $ts, strtoupper($level), $event, $text !== null ? $text : implode(' ', $body))));
    }
    inx_append_log($cfg['file'], $line, $cfg['max'], $cfg['keep']);
}

/** One event is one line: control characters (and U+2028 / U+2029) are written escaped, as the Rust forms do. */
function inx_log_clean($line)
{
    // C0, DEL, C1 (U+0080-009F), U+2028 / U+2029, bidirectional overrides U+202A-202E and isolates U+2066-2069.
    return preg_replace_callback('/[\x00-\x1f\x7f]|\xc2[\x80-\x9f]|\xe2\x80[\xa8-\xae]|\xe2\x81[\xa6-\xa9]/', function ($m) {
        $map = ["\n" => '\\n', "\r" => '\\r', "\t" => '\\t'];
        if (isset($map[$m[0]])) {
            return $map[$m[0]];
        }
        $b = $m[0];
        $c = strlen($b) === 1 ? ord($b) : (strlen($b) === 2 ? ((ord($b[0]) & 0x1f) << 6) | (ord($b[1]) & 0x3f)
            : ((ord($b[0]) & 0x0f) << 12) | ((ord($b[1]) & 0x3f) << 6) | (ord($b[2]) & 0x3f));
        return sprintf('\\u{%x}', $c);
    }, $line);
}

function inx_append_log($file, $line, $max, $keep)
{
    $dir = dirname($file);
    if (!is_dir($dir)) {
        @mkdir($dir, 0770, true);
        @chmod($dir, 02770);
    }
    clearstatcache(true, $file);
    $len = @filesize($file);
    if ($len && $len + strlen($line) + 1 > $max) {
        if ($keep <= 0) {
            @unlink($file);
        } else {
            @unlink("$file.$keep");
            for ($n = $keep - 1; $n >= 1; $n--) {
                @rename("$file.$n", "$file." . ($n + 1));
            }
            @rename($file, "$file.1");
        }
    }
    $new = !is_file($file);
    @file_put_contents($file, $line . "\n", FILE_APPEND | LOCK_EX);
    if ($new) {
        @chmod($file, 0660);
    }
}

/** null: suppress; 0: log; n > 0: log with repeated=n (the ones suppressed in the last window). */
function inx_fold(array $s, $key)
{
    $dir = $s['state_dir'] . '/log/fold';
    if (!is_dir($dir) && !@mkdir($dir, 0770, true)) {
        return 0;
    }
    $f = $dir . '/' . md5($key);
    $now = inx_now();
    $data = @file_get_contents($f);
    if ($data !== false) {
        list($start, $count) = array_map('intval', explode(' ', trim($data) . ' 0'));
        if ($now - $start < INX_FOLD_WINDOW) {
            @file_put_contents($f, $start . ' ' . ($count + 1));
            return null;
        }
        @file_put_contents($f, $now . ' 0');
        return $count;
    }
    @file_put_contents($f, $now . ' 0');
    return 0;
}

// ---------------------------------------------------------------------------------------------------------------
// The request path

function inx_request($dir, $script, $urlPath)
{
    // A config.php that stops PHP (a compile error) still never breaks the site: the original is sent.
    $s = inx_settings($dir, function ($message) use ($dir, $script, $urlPath) {
        $ignored = [];
        $s = inx_resolve($dir, [], $ignored);
        $s['errors'] = [$message];
        $rel = inx_rel_from_url($urlPath, inx_base_url($script), $why);
        $st = $rel === null ? false : @stat($s['root'] . '/' . $rel);
        if ($st === false || ($st['mode'] & 0170000) !== 0100000) {
            inx_plain(404, "Not found\n");
        } else {
            http_response_code(200);
            inx_send($s['root'] . '/' . $rel, inx_type($rel), $st, [], null);
        }
        inx_log_config_error($s);
    });
    $base = inx_base_url($script);

    // The path of the original relative to the root, validated as the core does (layout.rs).
    $rel = inx_rel_from_url($urlPath, $base, $why);
    if ($rel === null) {
        if ($s['ok']) {
            inx_log($s, 'debug', 'path.rejected', ['path' => $urlPath, 'error' => $why]);
        }
        if ($why === 'not an image') {
            inx_plain(404, "Not found\n");
        } else {
            inx_plain(400, "Bad request\n");
        }
        return;
    }
    $file = $s['root'] . '/' . $rel;
    $st = @stat($file);
    if ($st === false || ($st['mode'] & 0170000) !== 0100000) {
        inx_plain(404, "Not found\n");
        return;
    }

    if (!$s['ok']) {
        // A broken config.php never breaks the site: send the original as it is.
        inx_log_config_error($s);
        inx_send($file, inx_type($rel), $st, [], null);
        return;
    }
    $written = inx_sync_effective($s, $effective);
    if (is_string($written)) {
        inx_log($s, 'error', 'fs.error', ['error' => $written]);
    }

    if (!inx_in_scope($s, $rel)) {
        inx_send($file, inx_type($rel), $st, [], null);
        return;
    }
    // The settings changed after the cache was built (one more stat: <state_dir>/settings against effective.toml).
    // Until the converter has checked them, and while it rebuilds a stale cache, no old variant is sent.
    if (inx_settings_unchecked($s, $effective) && inx_can_rebuild($s)) {
        $headers = ['Vary: Accept'];
        if ($s['debug_header']) {
            $headers[] = 'X-Imagenext: original; reason=rebuilding';
        }
        inx_send($file, inx_type($rel), $st, $headers, $s['short_cache']);
        inx_finish_response();
        inx_start_rebuild($s, $effective);
        return;
    }
    $accept = isset($_SERVER['HTTP_ACCEPT']) ? (string) $_SERVER['HTTP_ACCEPT'] : '';
    $d = inx_decide($s, $rel, $st, $accept);
    if ($d['action'] === 'variant') {
        // Checked on open (decide.rs variant_is_current): a variant replaced or removed since the stat is not sent.
        $fh = @fopen($d['path'], 'rb');
        $vst = $fh === false ? false : @fstat($fh);
        if ($vst !== false && $vst['mtime'] === $st['mtime']) {
            // Another wanted format is not known yet (`smallest` with one made): short cache, convert after it.
            $layout = $d['convert'] ? inx_layout_state($s) : true;
            $convert = $d['convert'] && $layout === true;
            inx_send($d['path'], INX_MIME[$d['format']], $vst, inx_response_headers($s, $d, $convert), $d['convert'] ? $s['short_cache'] : $s['long_cache'], $fh, $d['format']);
            if ($layout !== true) {
                inx_log($s, 'error', $layout[0], ['error' => $layout[1]]);
            } elseif ($convert && $s['background'] === 'auto') {
                inx_finish_response();
                inx_start_conversion($s, $rel);
            }
            return;
        }
        if ($fh !== false) {
            fclose($fh);
        }
        $d = ['action' => 'original', 'convert' => true, 'vary' => true];
    }
    // The state directory is read only when a conversion is wanted (not on the hot path of a current variant).
    $layout = $d['convert'] ? inx_layout_state($s) : true;
    $convert = $d['convert'] && $layout === true;
    inx_send($file, inx_type($rel), $st, inx_response_headers($s, $d, $convert), $d['convert'] ? $s['short_cache'] : $s['long_cache']);
    if ($layout !== true) {
        inx_log($s, 'error', $layout[0], ['error' => $layout[1]]);
        return;
    }
    if ($convert && $s['background'] === 'auto') {
        inx_finish_response();
        inx_start_conversion($s, $rel);
    }
}

/** Vary and X-Imagenext for a decision ($convert: a conversion will be started after the response). */
function inx_response_headers(array $s, array $d, $convert)
{
    $headers = [];
    if ($d['action'] === 'variant' || $d['vary']) {
        $headers[] = 'Vary: Accept';
    }
    if ($s['debug_header']) {
        if ($d['action'] === 'variant') {
            $headers[] = 'X-Imagenext: variant=' . $d['format'] . ($convert ? '; converting' : '');
        } else {
            $headers[] = 'X-Imagenext: original' . ($d['convert'] ? '; reason=not-converted-yet' . ($convert ? '; converting' : '') : '; reason=rejected');
        }
    }
    return $headers;
}

function inx_log_config_error(array $s)
{
    $msg = implode('; ', $s['errors']);
    inx_log($s, 'error', 'config.error', ['error' => $msg]);
}

/** URL path of the site's root: the directory above imagenext/, with a trailing slash. */
function inx_base_url($script)
{
    $d = dirname(dirname($script));
    $d = str_replace('\\', '/', $d);
    return rtrim($d, '/') . '/';
}

function inx_rel_from_url($urlPath, $base, &$why)
{
    $why = '';
    if (strpos($urlPath, $base) !== 0) {
        $why = 'outside the site';
        return null;
    }
    $segments = [];
    foreach (explode('/', substr($urlPath, strlen($base))) as $raw) {
        if ($raw === '') {
            continue;
        }
        $seg = rawurldecode($raw);
        if (!preg_match('//u', $seg)) {
            $why = 'not UTF-8';
            return null;
        }
        if ($seg === '.' || $seg === '..' || strpbrk($seg, '/\\') !== false) {
            $why = 'traversal';
            return null;
        }
        if (preg_match('/[\x00-\x1f\x7f:*?"<>|]/', $seg)) {
            $why = 'bad character';
            return null;
        }
        $segments[] = $seg;
    }
    if (!$segments) {
        $why = 'empty';
        return null;
    }
    // Only images are ever sent: whatever route reaches imagenext.php (a custom rule, an ErrorDocument), it never
    // streams a script, config.php or another file of the site as it is.
    $last = end($segments);
    $dot = strrpos($last, '.');
    if ($dot === false || !in_array(strtolower(substr($last, $dot + 1)), INX_INPUT_EXTENSIONS, true)) {
        $why = 'not an image';
        return null;
    }
    return implode('/', $segments);
}

function inx_in_scope(array $s, $rel)
{
    $name = basename($rel);
    $dot = strrpos($name, '.');
    if ($dot === false || $dot === 0 || !in_array(strtolower(substr($name, $dot + 1)), $s['extensions'], true)) {
        return false;
    }
    foreach (explode('/', $rel) as $seg) {
        if ($seg[0] === '.') {
            return false;
        }
    }
    $full = $s['root'] . '/' . $rel;
    if (inx_inside($full, $s['cache_dir']) || inx_inside($full, $s['state_dir'])) {
        return false;
    }
    foreach ($s['exclude_re'] as $re) {
        if (preg_match($re, $rel)) {
            return false;
        }
    }
    return true;
}

/** True, or [event, message] when the state directory must not be used (cache.layout, state.mismatch). */
function inx_layout_state(array $s)
{
    $text = @file_get_contents($s['state_dir'] . '/settings');
    if ($text === false) {
        return true;
    }
    $values = [];
    foreach (preg_split('/\r?\n/', $text) as $line) {
        $p = strpos($line, '=');
        if ($p !== false) {
            $values[trim(substr($line, 0, $p))] = trim(substr($line, $p + 1));
        }
    }
    $layout = isset($values['layout']) ? $values['layout'] : '?';
    if ($layout !== INX_LAYOUT) {
        return ['cache.layout', "{$s['state_dir']} has cache layout $layout; this imagenext-php knows " . INX_LAYOUT . ' (serving originals; update imagenext-php or run imagenext-batch reset)'];
    }
    if (!isset($values['cache_dir']) || $values['cache_dir'] !== $s['cache_dir']) {
        $rec = isset($values['cache_dir']) ? $values['cache_dir'] : '?';
        return ['state.mismatch', "{$s['state_dir']} belongs to the cache $rec, not {$s['cache_dir']} (align cache_dir)"];
    }
    return true;
}

/** Which formats a client explicitly accepts (accept.rs: wildcards do not count, q=0 refuses). */
function inx_accepts($header)
{
    $a = ['avif' => false, 'webp' => false];
    foreach (explode(',', $header) as $item) {
        $parts = explode(';', $item);
        $media = strtolower(trim(array_shift($parts)));
        $refused = false;
        foreach ($parts as $p) {
            $p = trim($p);
            if (stripos($p, 'q=') === 0 && is_numeric(trim(substr($p, 2))) && (float) trim(substr($p, 2)) <= 0) {
                $refused = true;
            }
        }
        if ($refused) {
            continue;
        }
        if ($media === 'image/avif') {
            $a['avif'] = true;
        } elseif ($media === 'image/webp') {
            $a['webp'] = true;
        }
    }
    return $a;
}

/** The serve decision from the files (decide.rs with_files): variant and mark current while mtimes are equal. */
function inx_decide(array $s, $rel, array $st, $accept)
{
    $accepts = inx_accepts($accept);
    $convert = false;
    $vary = false;
    $best = null;
    foreach ($s['formats'] as $f) {
        $vpath = $s['cache_dir'] . '/' . $rel . '.' . $f;
        $v = @stat($vpath);
        if ($v !== false && $v['mtime'] === $st['mtime']) {
            $vary = true;
            if ($accepts[$f] && ($best === null || $v['size'] < $best[0])) {
                $best = [$v['size'], $f, $vpath];
            }
            continue;
        }
        $m = @stat($vpath . '.none');
        if ($m !== false && $m['mtime'] === $st['mtime']) {
            continue;
        }
        $convert = true;
        $vary = true;
    }
    if ($best !== null) {
        // Sent even when another wanted format is not known yet ($convert), as decide.rs does.
        return ['action' => 'variant', 'format' => $best[1], 'path' => $best[2], 'convert' => $convert, 'vary' => true];
    }
    return ['action' => 'original', 'convert' => $convert, 'vary' => $vary];
}

function inx_type($rel)
{
    $ext = strtolower(substr($rel, strrpos($rel, '.') + 1));
    if ($ext === 'png') {
        return 'image/png';
    }
    if ($ext === 'gif') {
        return 'image/gif';
    }
    return 'image/jpeg';
}

/**
 * What to send for a file (pure: no output): the status, the header lines in order as [line, replace], and the byte
 * range of the body. $server: $_SERVER (the request's If-None-Match, If-Modified-Since, If-Range, Range, method).
 * Returns ['status' => int, 'headers' => [[line, replace], ...], 'start' => int, 'length' => int, 'body' => bool].
 */
function inx_send_plan(array $st, $type, array $headers, $maxAge, $format, array $server)
{
    $size = (int) $st['size'];
    $mtime = (int) $st['mtime'];
    $etag = '"' . dechex($size) . '-' . dechex($mtime) . ($format !== '' ? '-' . $format : '') . '"';
    $lastModified = gmdate('D, d M Y H:i:s', $mtime) . ' GMT';
    $h = [['Content-Type: ' . $type, true], ['Last-Modified: ' . $lastModified, true], ['ETag: ' . $etag, true], ['Accept-Ranges: bytes', true]];
    foreach ($headers as $x) {
        $h[] = [$x, false];
    }
    if ($maxAge !== null) {
        $h[] = ['Cache-Control: public, max-age=' . $maxAge, true];
    }
    $plan = ['status' => 200, 'headers' => $h, 'start' => 0, 'length' => 0, 'body' => false];
    $inm = isset($server['HTTP_IF_NONE_MATCH']) ? (string) $server['HTTP_IF_NONE_MATCH'] : null;
    $ims = isset($server['HTTP_IF_MODIFIED_SINCE']) ? strtotime((string) $server['HTTP_IF_MODIFIED_SINCE']) : false;
    // If-None-Match compares weakly (a CDN may have turned the ETag into W/"...").
    $tags = $inm === null ? [] : array_map(function ($t) {
        $t = trim($t);
        return strncmp($t, 'W/', 2) === 0 ? substr($t, 2) : $t;
    }, explode(',', $inm));
    if (($inm !== null && (trim($inm) === '*' || in_array($etag, $tags, true)))
        || ($inm === null && $ims !== false && $ims >= $mtime)) {
        $plan['status'] = 304;
        return $plan;
    }
    $start = 0;
    $end = $size - 1;
    $range = isset($server['HTTP_RANGE']) ? (string) $server['HTTP_RANGE'] : '';
    // If-Range: a range of another version of the file must not be sent; send all of it (RFC 9110 13.1.5).
    if ($range !== '' && isset($server['HTTP_IF_RANGE'])) {
        $ir = trim((string) $server['HTTP_IF_RANGE']);
        if ($ir !== $etag && $ir !== $lastModified) {
            $range = '';
        }
    }
    if ($range !== '' && preg_match('/^bytes=(\d*)-(\d*)$/', trim($range), $m) && ($m[1] !== '' || $m[2] !== '')) {
        if ($m[1] === '') {
            $start = max(0, $size - (int) $m[2]);
        } else {
            $start = (int) $m[1];
            $end = $m[2] === '' ? $size - 1 : min((int) $m[2], $size - 1);
        }
        if ($start > $end || $start >= $size) {
            $plan['status'] = 416;
            $plan['headers'][] = ['Content-Range: bytes */' . $size, true];
            return $plan;
        }
        $plan['status'] = 206;
        $plan['headers'][] = ["Content-Range: bytes $start-$end/$size", true];
    }
    $length = $end - $start + 1;
    $plan['headers'][] = ['Content-Length: ' . $length, true];
    $plan['start'] = $start;
    $plan['length'] = $length;
    $plan['body'] = !(isset($server['REQUEST_METHOD']) && $server['REQUEST_METHOD'] === 'HEAD');
    return $plan;
}

/**
 * Sends a file with Last-Modified, ETag, 304 and single ranges, as Apache would for a static file. $fh: the file,
 * already opened (a variant checked on open), or null. $format: the variant's format, part of its ETag.
 */
function inx_send($path, $type, array $st, array $headers, $maxAge, $fh = null, $format = '')
{
    // Stops at a buffer that cannot be removed (it would loop forever otherwise).
    while (ob_get_level() > 0 && @ob_end_clean()) {
    }
    @ini_set('zlib.output_compression', '0');
    $plan = inx_send_plan($st, $type, $headers, $maxAge, $format, $_SERVER);
    foreach ($plan['headers'] as $h) {
        header($h[0], $h[1]);
    }
    if ($plan['status'] !== 200) {
        http_response_code($plan['status']);
    }
    if (!$plan['body']) {
        inx_close($fh);
        return;
    }
    if ($fh === null) {
        $fh = @fopen($path, 'rb');
        if ($fh === false) {
            return;
        }
    }
    if ($plan['start'] === 0 && $plan['length'] === (int) $st['size']) {
        fpassthru($fh);
    } else {
        $out = fopen('php://output', 'wb');
        stream_copy_to_stream($fh, $out, $plan['length'], $plan['start']);
        fclose($out);
    }
    fclose($fh);
}

function inx_close($fh)
{
    if (is_resource($fh)) {
        fclose($fh);
    }
}

function inx_plain($code, $text)
{
    http_response_code($code);
    header('Content-Type: text/plain; charset=utf-8');
    header('Cache-Control: no-store');
    echo $text;
}

/** Ends the response so the conversion starts after it (FPM, LiteSpeed; else flush and keep running). */
function inx_finish_response()
{
    ignore_user_abort(true);
    if (function_exists('fastcgi_finish_request')) {
        fastcgi_finish_request();
        return;
    }
    if (function_exists('litespeed_finish_request')) {
        litespeed_finish_request();
        return;
    }
    while (ob_get_level() > 0 && @ob_end_flush()) {
    }
    flush();
}

// ---------------------------------------------------------------------------------------------------------------
// Starting the bundled converter

/** bin/<os>-<arch>/imagenext-batch for this host, or null when none is bundled. */
function inx_binary($dir, &$platform = null)
{
    $os = strtolower(PHP_OS);
    $os = $os === 'linux' ? 'linux' : ($os === 'freebsd' ? 'freebsd' : $os);
    $machine = function_exists('php_uname') ? strtolower(php_uname('m')) : '';
    $arch = in_array($machine, ['x86_64', 'amd64'], true) ? 'amd64' : (in_array($machine, ['aarch64', 'arm64'], true) ? 'arm64' : ($machine === '' ? 'amd64' : $machine));
    $platform = "$os-$arch";
    $bin = "$dir/bin/$platform/imagenext-batch";
    return is_file($bin) ? $bin : null;
}

/** Makes the binary executable if an FTP client dropped the bit. */
function inx_ensure_executable($bin)
{
    if (is_executable($bin)) {
        return true;
    }
    @chmod($bin, 0755);
    clearstatcache(true, $bin);
    return is_executable($bin);
}

function inx_disabled($fn)
{
    if (!function_exists($fn)) {
        return true;
    }
    $list = array_map('trim', explode(',', strtolower((string) ini_get('disable_functions'))));
    return in_array(strtolower($fn), $list, true);
}

/** Which function can start a program, or null. */
function inx_exec_method()
{
    foreach (['proc_open', 'exec', 'shell_exec', 'popen'] as $fn) {
        if (!inx_disabled($fn)) {
            return $fn;
        }
    }
    return null;
}

function inx_start_conversion(array $s, $rel)
{
    // Free space on the file system of cache/ (min_free): below it, start nothing.
    if (!inx_disk_ok($s)) {
        return;
    }
    // At most `jobs` conversions at a time (the converter's slots in .state/slots).
    $busy = inx_slots_busy($s, $rel);
    if ($busy === 'busy' && inx_worth_starting_when_busy($s, $rel)) {
        // A deploy rewrote the original without changing it: the converter re-stamps it, and the whole site,
        // without a slot (issue #4). It gives up by itself when a real conversion is needed.
        $busy = false;
    }
    if ($busy !== false) {
        if ($busy === 'busy') {
            inx_log($s, 'debug', 'convert.busy', ['path' => $rel]);
        }
        return;
    }
    $bin = inx_binary($s['dir'], $platform);
    if ($bin === null) {
        inx_log($s, 'error', 'convert.spawn_failed', ['error' => "no bundled imagenext-batch for $platform (bin/$platform/imagenext-batch)"]);
        return;
    }
    if (!inx_ensure_executable($bin)) {
        inx_log($s, 'error', 'convert.spawn_failed', ['error' => "$bin is not executable and chmod 0755 failed"]);
        return;
    }
    $method = inx_exec_method();
    if ($method === null) {
        inx_log($s, 'error', 'convert.spawn_failed', ['error' => 'proc_open, exec, shell_exec and popen are disabled (use cron, or set background = off)']);
        return;
    }
    // The path comes from the request: it never reaches a command line. It goes to the converter's standard input
    // through a file with a random name; the command line holds only fixed words and paths this script made.
    $req = inx_request_file($s, $rel);
    if ($req === null) {
        inx_log($s, 'error', 'convert.spawn_failed', ['path' => $rel, 'error' => 'cannot write the request file in .state/requests']);
        return;
    }
    $args = [$bin, 'convert', '--config', $s['state_dir'] . '/effective.toml', '--stdin'];
    $err = inx_stderr_file($s);
    if (!inx_spawn($method, $args, $err, $req)) {
        @unlink($req);
        inx_log($s, 'error', 'convert.spawn_failed', ['path' => $rel, 'error' => "$method failed"]);
    }
}

/**
 * .state/requests/<random>.req holding the path (one line) for `convert --stdin`, or null. The shell removes it once
 * it is open as the converter's standard input; files left by starts that failed unnoticed go after an hour.
 */
function inx_request_file(array $s, $rel)
{
    $dir = $s['state_dir'] . '/requests';
    if (!is_dir($dir)) {
        inx_mkdir_state($s['state_dir']);
        @mkdir($dir, 0770, true);
        @chmod($dir, 02770);
    }
    foreach (glob($dir . '/*.req') ?: [] as $old) {
        if (@filemtime($old) < time() - 3600) {
            @unlink($old);
        }
    }
    $file = $dir . '/' . bin2hex(random_bytes(16)) . '.req';
    $fh = @fopen($file, 'x');
    if ($fh === false) {
        return null;
    }
    $ok = fwrite($fh, $rel . "\n") === strlen($rel) + 1;
    fclose($fh);
    if (!$ok) {
        @unlink($file);
        return null;
    }
    return $file;
}

/**
 * Quotes one argument for sh. Not escapeshellarg(): under the C locale (php-fpm started without LANG, as on EL)
 * it drops bytes that are not valid characters, so `日本語.jpg` reached the converter as `.jpg`.
 */
function inx_sh_quote($arg)
{
    return "'" . str_replace("'", "'\\''", (string) $arg) . "'";
}

/**
 * Starts a program detached (nohup, in the background, no inherited stdio). With $stdinFile, the program reads that
 * file as its standard input, and the file is removed as soon as it is open. Every argument is a fixed word or a path
 * this script made: nothing from a request is ever part of the command.
 */
function inx_spawn($method, array $args, $errFile, $stdinFile = null)
{
    if (($hook = inx_exec_hook()) !== null) {
        return (bool) $hook('spawn', $args, $stdinFile);
    }
    $prog = implode(' ', array_map('inx_sh_quote', $args));
    $cmd = $stdinFile === null
        ? 'nohup ' . $prog . ' </dev/null >/dev/null 2>>' . inx_sh_quote($errFile) . ' &'
        : '{ rm -f ' . inx_sh_quote($stdinFile) . '; exec nohup ' . $prog . '; } <' . inx_sh_quote($stdinFile)
            . ' >/dev/null 2>>' . inx_sh_quote($errFile) . ' &';
    switch ($method) {
        case 'proc_open':
            $null = ['file', '/dev/null', 'w'];
            $p = @proc_open($cmd, [0 => ['file', '/dev/null', 'r'], 1 => $null, 2 => $null], $pipes);
            if (!is_resource($p)) {
                return false;
            }
            return proc_close($p) === 0;
        case 'exec':
            $out = [];
            $code = 1;
            @exec($cmd, $out, $code);
            return $code === 0;
        case 'shell_exec':
            @shell_exec($cmd);
            return true;
        case 'popen':
            $h = @popen($cmd, 'r');
            if ($h === false) {
                return false;
            }
            pclose($h);
            return true;
    }
    return false;
}

/** Runs a program and waits: [exit code, stdout, stderr], or null when no function may start it. */
function inx_run(array $args, $timeout = 60)
{
    if (($hook = inx_exec_hook()) !== null) {
        return $hook('run', $args);
    }
    $method = inx_exec_method();
    if ($method === null) {
        return null;
    }
    if (function_exists('set_time_limit')) {
        @set_time_limit($timeout + 30);
    }
    if ($method === 'proc_open') {
        $p = @proc_open($args, [0 => ['file', '/dev/null', 'r'], 1 => ['pipe', 'w'], 2 => ['pipe', 'w']], $pipes);
        if (!is_resource($p)) {
            return [127, '', 'proc_open failed'];
        }
        $out = stream_get_contents($pipes[1]);
        $err = stream_get_contents($pipes[2]);
        fclose($pipes[1]);
        fclose($pipes[2]);
        return [proc_close($p), (string) $out, (string) $err];
    }
    $errFile = tempnam(sys_get_temp_dir(), 'inx');
    $cmd = implode(' ', array_map('inx_sh_quote', $args)) . ' </dev/null 2>' . inx_sh_quote($errFile);
    $out = [];
    $code = 1;
    if ($method === 'exec') {
        @exec($cmd, $out, $code);
        $out = implode("\n", $out);
    } else {
        // shell_exec / popen give no exit code: append it.
        $text = (string) @shell_exec($cmd . '; echo "@@exit=$?"');
        $code = preg_match('/@@exit=(\d+)\s*$/', $text, $m) ? (int) $m[1] : 1;
        $out = preg_replace('/@@exit=\d+\s*$/', '', $text);
    }
    $err = (string) @file_get_contents($errFile);
    @unlink($errFile);
    return [$code, $out, $err];
}

// ---------------------------------------------------------------------------------------------------------------
// Rebuilding the cache after the conversion settings changed (config.stale), as watch, server and the modules do

/**
 * True when <state_dir>/settings (the conversion settings the cache was built with) is older than effective.toml:
 * the settings may have changed since, and the converter has not confirmed them. A confirmed check touches settings
 * to now (not before effective.toml), so the steady state costs one stat. No settings file: nothing built yet. Times are seconds:
 * the same second counts as checked, since a first conversion right after effective.toml is written is common (a
 * settings change in the same second as a first conversion or a reset is not noticed until the next change).
 */
function inx_settings_unchecked(array $s, $effective)
{
    if ($effective === false || $effective === null) {
        return false;
    }
    $t = @filemtime($s['state_dir'] . '/settings');
    return $t !== false && $t < $effective;
}

/** Whether a rebuild can start from a request: background conversion on, a way to start programs, a binary. */
function inx_can_rebuild(array $s)
{
    return $s['background'] === 'auto' && inx_exec_method() !== null && inx_binary($s['dir']) !== null;
}

function inx_rebuild_lock_path(array $s)
{
    return $s['state_dir'] . '/rebuild.lock';
}

/** True while a rebuild holds its lock (refreshed between slices; stale after INX_STALE_AFTER). */
function inx_rebuilding(array $s)
{
    $m = @filemtime(inx_rebuild_lock_path($s));
    return $m !== false && inx_now() - $m < INX_STALE_AFTER;
}

/** Takes the rebuild lock (created exclusively; a stale one is taken over). */
function inx_take_rebuild_lock(array $s)
{
    $lock = inx_rebuild_lock_path($s);
    if (inx_rebuilding($s)) {
        return false;
    }
    if (is_file($lock)) {
        @unlink($lock);
    }
    if (!inx_mkdir_state($s['state_dir'])) {
        return false;
    }
    $fh = @fopen($lock, 'x');
    if ($fh === false) {
        return false;
    }
    fwrite($fh, 'pid=' . getmypid() . "\nstarted=" . inx_now() . "\n");
    fclose($fh);
    @chmod($lock, 0660);
    return true;
}

/**
 * Asks the bundled converter whether the cache is stale (`status --json`, reset_needed). Returns true (stale),
 * false (current: settings is touched to now, not before effective.toml, so requests stop asking) or a string (error).
 */
function inx_check_settings(array $s, $bin, $effective)
{
    $r = inx_run([$bin, 'status', '--json', '--config', $s['state_dir'] . '/effective.toml'], 300);
    if ($r === null) {
        return 'proc_open, exec, shell_exec and popen are disabled';
    }
    $j = json_decode($r[1], true);
    if ($r[0] !== 0 || !is_array($j) || !array_key_exists('reset_needed', $j)) {
        return 'imagenext-batch status failed (exit ' . $r[0] . '): ' . trim($r[2] !== '' ? $r[2] : $r[1]);
    }
    if ($j['reset_needed']) {
        return true;
    }
    $settings = $s['state_dir'] . '/settings';
    // Now, and never before effective.toml (a clock behind it). Not past it: equal seconds already count as checked,
    // and a time in the future would hide a config.php uploaded within the next second.
    if (!@touch($settings, max(inx_now(), (int) $effective))) {
        @touch($settings);
    }
    clearstatcache(true, $settings);
    $t = @filemtime($settings);
    if ($t !== false && $t < $effective) {
        return "cannot update the time of $settings";
    }
    return false;
}

/**
 * After the response: checks the settings and, when the cache is stale, starts the bundled converter in the
 * background to reset the cache and convert every image again (`reset --yes`, then `run` in slices). One at a time
 * (rebuild.lock). A failure keeps the lock, so the next try is INX_STALE_AFTER later, not on every request.
 */
function inx_start_rebuild(array $s, $effective)
{
    if (!inx_take_rebuild_lock($s)) {
        return;
    }
    $lock = inx_rebuild_lock_path($s);
    $bin = inx_binary($s['dir'], $platform);
    if ($bin === null || !inx_ensure_executable($bin)) {
        inx_log($s, 'error', 'convert.spawn_failed', ['error' => "no runnable imagenext-batch for $platform"]);
        return;
    }
    if (function_exists('set_time_limit')) {
        @set_time_limit(330);
    }
    $stale = inx_check_settings($s, $bin, $effective);
    if (is_string($stale)) {
        inx_log($s, 'error', 'config.stale', ['error' => $stale . ' (retried in 5 minutes)']);
        return;
    }
    if (!$stale) {
        @unlink($lock);
        return;
    }
    if (!inx_disk_ok($s)) {
        @unlink($lock);
        return;
    }
    inx_log($s, 'warn', 'config.stale', [], 'the cache was built with other conversion settings: rebuilding it in the background (originals are served until each image is converted again)');
    $method = inx_exec_method();
    $err = inx_stderr_file($s);
    // reset, then run in slices of INX_RUN_SLICE (touching the lock between them) until done; exit 3 (a run or cron
    // holds worker.lock): wait and try again. The lock is removed when the run ends; a failed reset keeps it.
    $script = 'L=$1; B=$2; C=$3; N=; command -v nice >/dev/null 2>&1 && N="nice -n 10"; '
        . '$N "$B" reset --yes --quiet --config "$C" || exit 1; '
        . 'while :; do touch "$L"; $N "$B" run --quiet --max-time ' . INX_RUN_SLICE . ' --config "$C"; r=$?; '
        . 'if [ "$r" = 4 ]; then continue; fi; if [ "$r" = 3 ]; then sleep 10; continue; fi; break; done; rm -f "$L"';
    if (!inx_spawn($method, ['sh', '-c', $script, 'sh', $lock, $bin, $s['state_dir'] . '/effective.toml'], $err)) {
        inx_log($s, 'error', 'convert.spawn_failed', ['error' => "$method failed (rebuild)"]);
    }
}

/** .state/log/batch-stderr.log, created and rotated (256 KiB, one old file). */
function inx_stderr_file(array $s)
{
    $err = $s['state_dir'] . '/log/batch-stderr.log';
    if (!is_dir(dirname($err))) {
        inx_mkdir_state($s['state_dir']);
        @mkdir(dirname($err), 0770, true);
        @chmod(dirname($err), 02770);
    }
    if (@filesize($err) > 262144) {
        @rename($err, $err . '.1');
    }
    return $err;
}

/** [done, total] of the images while a rebuild runs, from `status --json`; null when unknown. */
function inx_rebuild_progress(array $s)
{
    $bin = inx_binary($s['dir']);
    if ($bin === null || !inx_ensure_executable($bin)) {
        return null;
    }
    $r = inx_run([$bin, 'status', '--json', '--config', $s['state_dir'] . '/effective.toml'], 60);
    $j = $r === null ? null : json_decode($r[1], true);
    if (!is_array($j) || !isset($j['originals'], $j['unconverted'])) {
        return null;
    }
    return [(int) $j['originals'] - (int) $j['unconverted'], (int) $j['originals']];
}

/** false (a slot is free), 'busy' (every slot taken) or 'converting' (this image already is). */
function inx_slots_busy(array $s, $rel)
{
    $dir = $s['state_dir'] . '/slots';
    if (!is_dir($dir)) {
        return false;
    }
    $now = inx_now();
    $taken = 0;
    for ($n = 0; $n < $s['jobs']; $n++) {
        $f = "$dir/$n.lock";
        $m = @filemtime($f);
        if ($m === false || $now - $m >= INX_STALE_AFTER) {
            continue;
        }
        $text = (string) @file_get_contents($f);
        if (preg_match('/^path=(.*)$/m', $text, $mm) && $mm[1] === $rel) {
            return 'converting';
        }
        $taken++;
    }
    return $taken >= $s['jobs'] ? 'busy' : false;
}

/**
 * Every slot is busy: start the converter anyway when each wanted format has a variant or mark and one of them carries
 * another time than the original (what a deploy that rewrote the file leaves), unless a converter is re-stamping the
 * site now (.state/restamp.lock). As slots.rs worth_starting_when_busy.
 */
function inx_worth_starting_when_busy(array $s, $rel)
{
    // Re-stamping needs the digest in the records.
    if (isset($s['user']['records']) && $s['user']['records'] === 'off') {
        return false;
    }
    $st = @stat($s['root'] . '/' . $rel);
    if ($st === false) {
        return false;
    }
    $differs = false;
    foreach ($s['formats'] as $f) {
        $vpath = $s['cache_dir'] . '/' . $rel . '.' . $f;
        $v = @stat($vpath);
        if ($v === false) {
            $v = @stat($vpath . '.none');
        }
        if ($v === false) {
            return false;
        }
        if ($v['mtime'] !== $st['mtime']) {
            $differs = true;
        }
    }
    if (!$differs) {
        return false;
    }
    $m = @filemtime($s['state_dir'] . '/restamp.lock');
    return $m === false || inx_now() - $m >= INX_STALE_AFTER;
}

/** min_free: true when conversions may start; logs disk.low / disk.ok on transitions. */
function inx_disk_ok(array $s)
{
    if ($s['min_free'] <= 0 || inx_disabled('disk_free_space')) {
        return true;
    }
    $dir = $s['cache_dir'];
    while (!is_dir($dir) && $dir !== dirname($dir)) {
        $dir = dirname($dir);
    }
    $free = @disk_free_space($dir);
    if ($free === false) {
        return true;
    }
    $marker = $s['state_dir'] . '/disk.low';
    $low = $free < $s['min_free'];
    $was = is_file($marker);
    if ($low && !$was) {
        inx_mkdir_state($s['state_dir']);
        @file_put_contents($marker, (string) inx_now());
        inx_log($s, 'warn', 'disk.low', ['free' => inx_bytes($free), 'min_free' => inx_bytes($s['min_free'])]);
    } elseif (!$low && $was) {
        @unlink($marker);
        inx_log($s, 'info', 'disk.ok', ['free' => inx_bytes($free)]);
    }
    return !$low;
}

function inx_bytes($n)
{
    foreach (['GB' => 1073741824, 'MB' => 1048576, 'KB' => 1024] as $u => $m) {
        if ($n >= $m) {
            return round($n / $m, 1) . $u;
        }
    }
    return $n . 'B';
}

// ---------------------------------------------------------------------------------------------------------------
// The .htaccess block for the site's root

/** URL path of a file system path, walking up from imagenext/ (whose URL is known). Null when outside. */
function inx_url_of($fsPath, $dir, $script)
{
    $fs = $dir;
    $url = rtrim(dirname($script), '/');
    for ($i = 0; $i < 8; $i++) {
        if ($fsPath === $fs) {
            return $url === '' ? '/' : $url;
        }
        if (inx_inside($fsPath, $fs)) {
            return $url . '/' . substr($fsPath, strlen(rtrim($fs, '/')) + 1);
        }
        if ($url === '' || $fs === dirname($fs)) {
            return null;
        }
        $fs = dirname($fs);
        $url = rtrim(dirname($url), '/');
        if ($url === '\\' || $url === '.') {
            $url = '';
        }
    }
    return null;
}

/** Escapes a path for an Apache argument in double quotes. */
function inx_apache_quote($s)
{
    return '"' . str_replace(['\\', '"'], ['\\\\', '\\"'], $s) . '"';
}

/** The rules for the site's .htaccess: imagenext.php serves every image (serve = php), or Apache serves variants. */
function inx_htaccess_block(array $s, $script)
{
    $ext = '(?:' . implode('|', array_map(function ($e) {
        return preg_quote($e, '/');
    }, array_unique($s['extensions']))) . ')';
    $pattern = '^(.+\.' . $ext . ')$';
    $L = [];
    $L[] = '# BEGIN image/next';
    $L[] = '# imagenext-php: generated by imagenext.php?setup (serve: ' . $s['serve'] . ', policy: ' . $s['policy'] . '). Keep it above';
    $L[] = '# other rules (WordPress etc.). Generate it again after changing serve, policy, extensions, exclude, cache_dir or the';
    $L[] = '# caching settings.';
    $L[] = '<IfModule mod_rewrite.c>';
    $L[] = '  RewriteEngine On';
    // Not sent to PHP: names with a dot segment and excluded paths (Apache serves them as before).
    $skip = ['  RewriteCond $1 !(?:^|/)\.'];
    foreach ($s['exclude_re'] as $re) {
        $skip[] = '  RewriteCond $1 !' . str_replace(' ', '\\x20', substr($re, 1, -1));
    }
    if ($s['serve'] === 'php') {
        $L[] = '  # Every existing image goes to imagenext.php, which compares the original with its variants (an original';
        $L[] = '  # replaced under the same name is picked up on its next request) and sends the right one.';
        $L[] = '  RewriteCond %{REQUEST_METHOD} ^(?:GET|HEAD)$';
        $L[] = '  RewriteCond %{REQUEST_FILENAME} -f';
        $L = array_merge($L, $skip);
        $L[] = "  RewriteRule $pattern $script [NC,L]";
        $L[] = '</IfModule>';
        $L[] = '# END image/next';
        return implode("\n", $L) . "\n";
    }
    $cacheUrl = inx_url_of($s['cache_dir'], $s['dir'], $script);
    if ($cacheUrl === null) {
        return null;
    }
    $cacheUrl = rtrim($cacheUrl, '/') . '/';
    $c = rtrim($s['cache_dir'], '/');
    foreach ($s['formats'] as $f) {
        $L[] = "  # A $f variant exists and the browser accepts it: Apache sends it.";
        $L[] = '  RewriteCond %{HTTP_ACCEPT} image/' . $f . '(?![^,]*;\s*q=0(?:\.0*)?\s*(?:,|$))';
        $L[] = '  RewriteCond %{REQUEST_FILENAME} -f';
        $L[] = '  RewriteCond ' . inx_apache_quote("$c/\$1.$f") . ' -f';
        $L[] = "  RewriteRule $pattern $cacheUrl\$1.$f [NC,T=" . INX_MIME[$f] . ',E=IMAGENEXT_VARIANT:1,L]';
    }
    $done = function () use ($s, $c) {
        $out = [];
        foreach ($s['formats'] as $f) {
            $out[] = '  RewriteCond ' . inx_apache_quote("$c/\$1.$f") . ' -f [OR]';
            $out[] = '  RewriteCond ' . inx_apache_quote("$c/\$1.$f.none") . ' -f';
        }
        return $out;
    };
    $L[] = '  # Every format is done (a variant or a mark): Apache sends the original.';
    $L[] = '  RewriteCond %{REQUEST_FILENAME} -f';
    $L = array_merge($L, $done());
    $n = count($s['formats']);
    foreach ($s['formats'] as $i => $f) {
        $L[] = '  RewriteCond ' . inx_apache_quote("$c/\$1.$f") . ' -f' . ($i < $n - 1 ? ' [OR]' : '');
    }
    $L[] = "  RewriteRule $pattern - [NC,E=IMAGENEXT_ORIGINAL_VARY:1,L]";
    $L[] = '  RewriteCond %{REQUEST_FILENAME} -f';
    $L = array_merge($L, $done());
    $L[] = "  RewriteRule $pattern - [NC,E=IMAGENEXT_ORIGINAL:1,L]";
    $L[] = '  # The rest: imagenext.php sends the original and converts it after the response.';
    $L[] = '  RewriteCond %{REQUEST_FILENAME} -f';
    $L = array_merge($L, $skip);
    $L[] = "  RewriteRule $pattern $script [NC,L]";
    $L[] = '</IfModule>';
    $L[] = '<IfModule mod_headers.c>';
    $L[] = '  Header append Vary Accept env=REDIRECT_IMAGENEXT_VARIANT';
    $L[] = '  Header append Vary Accept env=IMAGENEXT_ORIGINAL_VARY';
    if ($s['long_cache'] !== null) {
        foreach (['REDIRECT_IMAGENEXT_VARIANT', 'IMAGENEXT_ORIGINAL_VARY', 'IMAGENEXT_ORIGINAL'] as $env) {
            $L[] = '  Header set Cache-Control "public, max-age=' . $s['long_cache'] . '" env=' . $env;
        }
    }
    $L[] = '</IfModule>';
    $L[] = 'AddType image/webp .webp';
    $L[] = 'AddType image/avif .avif';
    $L[] = '# END image/next';
    return implode("\n", $L) . "\n";
}

/**
 * 'ok', 'missing', 'outdated' or 'below' (pasted after other rewrite rules), and the file's path. Rules above the block
 * that only refuse (`[F]`, `[G]`: hotlink protection, blocked agents) are fine there: they must run first, or the
 * block's `[L]` would hand images to imagenext.php past them.
 */
function inx_htaccess_state(array $s, $block)
{
    $file = $s['root'] . '/.htaccess';
    $text = @file_get_contents($file);
    if ($text === false) {
        return ['missing', $file];
    }
    $text = str_replace("\r\n", "\n", $text);
    $start = strpos($text, '# BEGIN image/next');
    $end = strpos($text, '# END image/next');
    if ($start === false || $end === false) {
        return ['missing', $file];
    }
    $mine = substr($text, $start, $end - $start + strlen('# END image/next')) . "\n";
    $before = substr($text, 0, $start);
    preg_match_all('/^\s*(RewriteRule|RewriteCond)\b.*$/mi', $before, $lines);
    foreach ($lines[0] as $i => $line) {
        $isRule = strcasecmp($lines[1][$i], 'RewriteRule') === 0;
        // A rule that rewrites, or a condition left last (it would apply to the block's first rule).
        if ($isRule ? !inx_rule_refuses($line) : $i === count($lines[0]) - 1) {
            return ['below', $file];
        }
    }
    return [trim($mine) === trim($block) ? 'ok' : 'outdated', $file];
}

/** True when a RewriteRule line only refuses the request: its flags include F / forbidden or G / gone. */
function inx_rule_refuses($rule)
{
    if (!preg_match('/\[([^\]]*)\]\s*$/', rtrim($rule), $m)) {
        return false;
    }
    foreach (explode(',', $m[1]) as $flag) {
        if (in_array(strtolower(trim($flag)), ['f', 'forbidden', 'g', 'gone'], true)) {
            return true;
        }
    }
    return false;
}

// ---------------------------------------------------------------------------------------------------------------
// ?setup and ?status

function inx_admin($page, $dir = __DIR__)
{
    $script = inx_script_name();
    $s = inx_settings($dir, function ($message) {
        http_response_code(200);
        header('Content-Type: text/plain; charset=utf-8');
        echo $message . "\n\nFix imagenext/config.php and upload it again; images are served as they are meanwhile.\n";
    });
    header('Cache-Control: no-store');
    header('X-Frame-Options: DENY');
    header('X-Content-Type-Options: nosniff');
    header("Content-Security-Policy: default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src 'self' data:");
    header('Referrer-Policy: no-referrer');

    if ($s['token'] === '' && !$s['loaded']) {
        inx_page_head(inx_t('title'), $script, false);
        echo '<h2>config.php</h2><pre class="bad">' . inx_h(implode("\n", $s['errors'])) . '</pre><p>' . inx_t('config_broken') . '</p></body></html>';
        return;
    }
    if ($s['token'] === '') {
        inx_page_no_token($s, $script);
        return;
    }
    $method = isset($_SERVER['REQUEST_METHOD']) ? $_SERVER['REQUEST_METHOD'] : 'GET';
    if ($method === 'POST' && isset($_POST['token'])) {
        inx_login($s, $script, $page);
        return;
    }
    if (isset($_GET['logout'])) {
        setcookie('imagenext_admin', '', time() - 3600, dirname($script) . '/');
        header('Location: ' . $script . '?' . $page);
        http_response_code(303);
        return;
    }
    if (!inx_authenticated($s)) {
        inx_page_login($s, $script, $page, null);
        return;
    }
    if ($method === 'POST' && isset($_POST['action'])) {
        inx_action($s, $script, (string) $_POST['action']);
        return;
    }
    if ($s['ok']) {
        $w = inx_write_effective($s);
        if (is_string($w)) {
            $s['errors'][] = $w;
        }
    }
    if ($page === 'status') {
        inx_page_status($s, $script);
    } else {
        inx_page_setup($s, $script);
    }
    // With 'serve' => 'direct' Apache sends existing variants without PHP: opening this page also starts a rebuild.
    if ($s['ok']) {
        clearstatcache();
        $effective = @filemtime($s['state_dir'] . '/effective.toml');
        if (inx_settings_unchecked($s, $effective) && inx_can_rebuild($s)) {
            inx_finish_response();
            inx_start_rebuild($s, $effective);
        }
    }
}

/** The rebuild line of ?setup and ?status, or ''. */
function inx_rebuild_notice(array $s)
{
    if (!$s['ok']) {
        return '';
    }
    if (inx_rebuilding($s)) {
        $p = inx_rebuild_progress($s);
        return '<p class="warn">' . ($p === null ? inx_t('rebuilding_unknown') : inx_t('rebuilding', $p[0], $p[1])) . '</p>';
    }
    if (inx_settings_unchecked($s, @filemtime($s['state_dir'] . '/effective.toml'))) {
        return '<p class="warn">' . inx_t(inx_can_rebuild($s) ? 'settings_checking' : 'settings_convert_now') . '</p>';
    }
    return '';
}

function inx_cookie_value($s, $expires)
{
    return $expires . '.' . hash_hmac('sha256', 'imagenext-admin|' . $expires, $s['token']);
}

function inx_authenticated(array $s)
{
    $c = isset($_COOKIE['imagenext_admin']) ? (string) $_COOKIE['imagenext_admin'] : '';
    $p = strpos($c, '.');
    if ($p === false) {
        return false;
    }
    $expires = (int) substr($c, 0, $p);
    return $expires > inx_now() && hash_equals(inx_cookie_value($s, $expires), $c);
}

function inx_csrf(array $s)
{
    $c = isset($_COOKIE['imagenext_admin']) ? (string) $_COOKIE['imagenext_admin'] : '';
    return hash_hmac('sha256', 'csrf|' . $c, $s['token']);
}

/**
 * Who is guessing: a short hash of the client's address (an IPv6 address by its /64, which one client usually
 * holds whole). Failures are counted per client, so one visitor guessing cannot lock the administrator out.
 */
function inx_client_key()
{
    $ip = isset($_SERVER['REMOTE_ADDR']) ? (string) $_SERVER['REMOTE_ADDR'] : '';
    if (strpos($ip, ':') !== false) {
        $bin = @inet_pton($ip);
        if ($bin !== false && strlen($bin) === 16) {
            $ip = bin2hex(substr($bin, 0, 8)) . '::/64';
        }
    }
    return substr(hash('sha256', $ip), 0, 16);
}

/** The failures of the last ten minutes: [[client key, time], ...], at most 1000 (the newest). */
function inx_login_failures($f)
{
    $out = [];
    foreach (preg_split('/\n/', (string) @file_get_contents($f), -1, PREG_SPLIT_NO_EMPTY) as $line) {
        $p = explode(' ', trim($line));
        if (count($p) === 2 && (int) $p[1] > inx_now() - 600) {
            $out[] = [$p[0], (int) $p[1]];
        }
    }
    return array_slice($out, -1000);
}

function inx_login(array $s, $script, $page)
{
    // Slow down guessing: at most 10 failures per client per 10 minutes.
    $f = $s['state_dir'] . '/login-failures';
    $me = inx_client_key();
    $fails = inx_login_failures($f);
    $mine = count(array_filter($fails, function ($x) use ($me) {
        return $x[0] === $me;
    }));
    if ($mine >= 10) {
        inx_page_login($s, $script, $page, inx_t('login_wait'));
        return;
    }
    $token = trim((string) $_POST['token']);
    if (!hash_equals($s['token'], hash('sha256', $token))) {
        $fails[] = [$me, inx_now()];
        inx_mkdir_state($s['state_dir']);
        @file_put_contents($f, implode("\n", array_map(function ($x) {
            return $x[0] . ' ' . $x[1];
        }, array_slice($fails, -1000))) . "\n");
        sleep(1);
        inx_page_login($s, $script, $page, inx_t('login_wrong'));
        return;
    }
    // This client's failures are forgotten; the others' still count.
    $others = array_filter($fails, function ($x) use ($me) {
        return $x[0] !== $me;
    });
    if ($others) {
        @file_put_contents($f, implode("\n", array_map(function ($x) {
            return $x[0] . ' ' . $x[1];
        }, $others)) . "\n");
    } else {
        @unlink($f);
    }
    $expires = inx_now() + 12 * 3600;
    $secure = !empty($_SERVER['HTTPS']) && $_SERVER['HTTPS'] !== 'off';
    if (PHP_VERSION_ID >= 70300) {
        setcookie('imagenext_admin', inx_cookie_value($s, $expires), [
            'expires' => $expires, 'path' => dirname($script) . '/', 'secure' => $secure, 'httponly' => true, 'samesite' => 'Strict',
        ]);
    } else {
        setcookie('imagenext_admin', inx_cookie_value($s, $expires), $expires, dirname($script) . '/; samesite=Strict', '', $secure, true);
    }
    http_response_code(303);
    header('Location: ' . $script . '?' . $page);
}

function inx_action(array $s, $script, $action)
{
    header('Content-Type: application/json; charset=utf-8');
    $given = isset($_POST['csrf']) ? (string) $_POST['csrf'] : '';
    if (!hash_equals(inx_csrf($s), $given)) {
        http_response_code(403);
        echo json_encode(['error' => 'forbidden']);
        return;
    }
    if (!$s['ok']) {
        echo json_encode(['code' => 2, 'output' => implode("\n", $s['errors'])]);
        return;
    }
    inx_write_effective($s);
    $bin = inx_binary($s['dir'], $platform);
    if ($bin === null || !inx_ensure_executable($bin)) {
        echo json_encode(['code' => 127, 'output' => inx_t('bin_missing', $platform)]);
        return;
    }
    $conf = $s['state_dir'] . '/effective.toml';
    if ($action === 'run') {
        if (!inx_disk_ok($s)) {
            echo json_encode(['code' => 1, 'output' => inx_t('disk_low_text')]);
            return;
        }
        // A background rebuild is running: wait for it (exit 3 makes the page retry in 10 seconds).
        if (inx_rebuilding($s)) {
            $p = inx_rebuild_progress($s);
            echo json_encode(['code' => 3, 'output' => $p === null ? inx_t('rebuilding_unknown') : inx_t('rebuilding', $p[0], $p[1])], JSON_UNESCAPED_UNICODE);
            return;
        }
        // The conversion settings changed: reset the cache first, as the background rebuild would.
        clearstatcache();
        $effective = @filemtime($conf);
        if (inx_settings_unchecked($s, $effective) && inx_take_rebuild_lock($s)) {
            $stale = inx_check_settings($s, $bin, $effective);
            $reset = null;
            if ($stale === true) {
                inx_log($s, 'warn', 'config.stale', [], 'the cache was built with other conversion settings: resetting it (Convert now)');
                $reset = inx_run([$bin, 'reset', '--yes', '--config', $conf], 300);
            }
            @unlink(inx_rebuild_lock_path($s));
            if (is_string($stale)) {
                echo json_encode(['code' => 1, 'output' => $stale], JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
                return;
            }
            if ($reset !== null && $reset[0] !== 0) {
                echo json_encode(['code' => $reset[0], 'output' => trim($reset[1] . "\n" . $reset[2])], JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
                return;
            }
        }
        $r = inx_run([$bin, 'run', '--max-time', INX_RUN_SLICE, '--config', $conf], 60);
    } else {
        http_response_code(400);
        echo json_encode(['error' => 'unknown action']);
        return;
    }
    if ($r === null) {
        echo json_encode(['code' => 126, 'output' => inx_t('no_exec')]);
        return;
    }
    echo json_encode(['code' => $r[0], 'output' => trim($r[1] . "\n" . $r[2])], JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
}

/** The host checks shown on ?setup: [status ok|warn|bad, title, detail]. */
function inx_checks(array $s, $script, array &$facts)
{
    $c = [];
    $c[] = $s['ok'] ? ['ok', inx_t('c_config'), inx_t('c_config_ok')] : ['bad', inx_t('c_config'), implode("\n", $s['errors'])];

    $c[] = is_file($s['dir'] . '/.htaccess') && strpos((string) @file_get_contents($s['dir'] . '/.htaccess'), 'REDIRECT_STATUS') !== false
        ? ['ok', inx_t('c_protect'), inx_t('c_protect_ok')]
        : ['bad', inx_t('c_protect'), inx_t('c_protect_bad')];

    foreach ([[$s['state_dir'], true], [$s['cache_dir'], false]] as $d) {
        $path = $d[0];
        if (!is_dir($path)) {
            $d[1] ? inx_mkdir_state($path) : @mkdir($path, $s['dir_mode'], true);
        }
        clearstatcache(true, $path);
        if (!(is_dir($path) && is_writable($path))) {
            $c[] = ['bad', inx_t('c_dir', inx_rel_display($path, $s)), inx_t('c_dir_bad')];
        } elseif ($d[1] && DIRECTORY_SEPARATOR === '/' && (@fileperms($path) & 0002)) {
            // .state holds effective.toml, which chooses where the converter writes: not for every account.
            $c[] = ['bad', inx_t('c_dir', inx_rel_display($path, $s)), inx_t('c_dir_world', sprintf('%04o', @fileperms($path) & 07777))];
        } else {
            $c[] = ['ok', inx_t('c_dir', inx_rel_display($path, $s)), inx_t('c_dir_ok')];
        }
    }

    $method = inx_exec_method();
    $facts['exec'] = $method;
    $c[] = $method !== null
        ? ['ok', inx_t('c_exec'), inx_t('c_exec_ok', $method)]
        : ['bad', inx_t('c_exec'), inx_t('c_exec_bad')];

    $bin = inx_binary($s['dir'], $platform);
    $facts['platform'] = $platform;
    $facts['bin'] = $bin;
    $facts['bin_ok'] = false;
    if ($bin === null) {
        $c[] = ['bad', inx_t('c_bin'), inx_t('bin_missing', $platform)];
    } elseif (!inx_ensure_executable($bin)) {
        $c[] = ['bad', inx_t('c_bin'), inx_t('c_bin_noexec', inx_rel_display($bin, $s))];
    } elseif ($method === null) {
        $c[] = ['warn', inx_t('c_bin'), inx_t('c_bin_untested', inx_rel_display($bin, $s))];
    } else {
        $r = inx_run([$bin, 'version'], 20);
        if ($r !== null && $r[0] === 0) {
            $facts['bin_ok'] = true;
            $first = strtok(trim($r[1]), "\n");
            $c[] = ['ok', inx_t('c_bin'), inx_rel_display($bin, $s) . "\n" . $first];
        } else {
            $c[] = ['bad', inx_t('c_bin'), inx_t('c_bin_fail', inx_rel_display($bin, $s), $r === null ? '' : trim($r[2] . ' (exit ' . $r[0] . ')'))];
        }
    }

    $ob = (string) ini_get('open_basedir');
    if ($ob === '') {
        $c[] = ['ok', 'open_basedir', inx_t('c_ob_none')];
    } else {
        $inside = false;
        foreach (explode(PATH_SEPARATOR, $ob) as $p) {
            $p = rtrim($p, '/');
            if ($p !== '' && ($s['dir'] === $p || inx_inside($s['dir'], $p))) {
                $inside = true;
            }
        }
        $c[] = $inside ? ['ok', 'open_basedir', $ob] : ['bad', 'open_basedir', inx_t('c_ob_bad', $ob)];
    }

    $finish = function_exists('fastcgi_finish_request') || function_exists('litespeed_finish_request');
    $c[] = ['ok', inx_t('c_after'), $finish ? inx_t('c_after_fcgi') : inx_t('c_after_flush')];

    $c[] = ['ok', inx_t('c_serve'), inx_t($s['serve'] === 'php' ? 'c_serve_php' : 'c_serve_direct')];

    if ($s['background'] === 'off') {
        $c[] = ['warn', 'background', inx_t('c_bg_off')];
    }

    $free = inx_disabled('disk_free_space') ? false : @disk_free_space(is_dir($s['cache_dir']) ? $s['cache_dir'] : $s['dir']);
    if ($free !== false) {
        $c[] = $s['min_free'] > 0 && $free < $s['min_free']
            ? ['bad', inx_t('c_disk'), inx_t('c_disk_low', inx_bytes($free), inx_bytes($s['min_free']))]
            : ['ok', inx_t('c_disk'), inx_bytes($free)];
    }
    $layout = inx_layout_state($s);
    if ($layout !== true) {
        $c[] = ['bad', $layout[0], $layout[1]];
    }
    return $c;
}

function inx_rel_display($path, array $s)
{
    $parent = dirname($s['dir']);
    return inx_inside($path, $parent) ? substr($path, strlen(rtrim($parent, '/')) + 1) : $path;
}

/**
 * Up to five URLs of images whose variant is current, for the browser test. Images under a directory that has its own
 * .htaccess are left out (often a protected directory: their URL answers 403); the test also skips 401 / 403.
 */
function inx_samples(array $s, $script)
{
    $base = inx_base_url($script);
    $stack = [$s['cache_dir']];
    $seen = 0;
    $found = [];
    $guarded = [];
    while ($stack && $seen < 2000 && count($found) < 5) {
        $d = array_pop($stack);
        $h = @opendir($d);
        if ($h === false) {
            continue;
        }
        while (($e = readdir($h)) !== false && count($found) < 5) {
            $seen++;
            if ($e === '.' || $e === '..') {
                continue;
            }
            $p = "$d/$e";
            if (is_dir($p)) {
                $stack[] = $p;
            } elseif (preg_match('/\.(webp|avif)$/', $e, $m)) {
                $rel = substr($p, strlen($s['cache_dir']) + 1, -strlen($m[0]));
                if (inx_guarded($s['root'], $rel, $guarded)) {
                    continue;
                }
                if (is_file($s['root'] . '/' . $rel) && @filemtime($p) === @filemtime($s['root'] . '/' . $rel)) {
                    $found[] = $base . implode('/', array_map('rawurlencode', explode('/', $rel)));
                }
            }
        }
        closedir($h);
    }
    return $found;
}

/** True when a directory between the root and $rel (the root excluded) has its own .htaccess. */
function inx_guarded($root, $rel, array &$memo)
{
    $dir = '';
    $parts = explode('/', $rel);
    array_pop($parts);
    foreach ($parts as $seg) {
        $dir .= ($dir === '' ? '' : '/') . $seg;
        if (!isset($memo[$dir])) {
            $memo[$dir] = is_file($root . '/' . $dir . '/.htaccess');
        }
        if ($memo[$dir]) {
            return true;
        }
    }
    return false;
}

// ---------------------------------------------------------------------------------------------------------------
// Pages

function inx_lang()
{
    static $lang = null;
    if ($lang === null) {
        if (isset($_GET['lang']) && in_array($_GET['lang'], ['en', 'ja'], true)) {
            $lang = $_GET['lang'];
        } else {
            $al = isset($_SERVER['HTTP_ACCEPT_LANGUAGE']) ? strtolower($_SERVER['HTTP_ACCEPT_LANGUAGE']) : '';
            $lang = strpos($al, 'ja') === 0 ? 'ja' : 'en';
        }
    }
    return $lang;
}

function inx_t($key, ...$args)
{
    static $m = null;
    if ($m === null) {
        $m = inx_messages();
    }
    $l = inx_lang();
    $text = isset($m[$key][$l]) ? $m[$key][$l] : (isset($m[$key]['en']) ? $m[$key]['en'] : $key);
    return $args ? vsprintf($text, $args) : $text;
}

function inx_messages()
{
    return [
        'title' => ['en' => 'image/next setup', 'ja' => 'image/next のセットアップ'],
        'status_title' => ['en' => 'image/next status', 'ja' => 'image/next の状況'],
        'token_title' => ['en' => 'Set the admin token', 'ja' => '管理用トークンを設定する'],
        'token_intro' => [
            'en' => 'imagenext/config.php has no valid admin_token_sha256 yet. Here is a new token, made just now for you:',
            'ja' => 'imagenext/config.php に有効な admin_token_sha256 がまだありません。いま作った新しいトークンです：',
        ],
        'token_keep' => [
            'en' => 'Keep the token (for example in your password manager): you enter it to log in. Then put this line in imagenext/config.php, in place of the empty admin_token_sha256, and upload config.php again:',
            'ja' => 'トークンは控えておいてください（パスワード管理ツールなど）。ログインのときに入力します。次に、imagenext/config.php の空の admin_token_sha256 をこの行に置き換えて、config.php をアップロードし直します：',
        ],
        'token_then' => [
            'en' => 'Then reload this page. (Only the hash is stored on the server. The page suggests another token each time it is opened; use the pair you copied.)',
            'ja' => 'そのあとこのページを再読み込みしてください。（サーバーにはハッシュだけを置きます。このページは開くたびに別のトークンを提案するので、写した組をそのまま使ってください）',
        ],
        'config_broken' => [
            'en' => 'Fix imagenext/config.php and upload it again, then reload this page. Until then the site serves the originals unchanged.',
            'ja' => 'imagenext/config.php を直してアップロードし直し、このページを再読み込みしてください。それまでサイトはオリジナルをそのまま配信します。',
        ],
        'login' => ['en' => 'Log in', 'ja' => 'ログイン'],
        'token' => ['en' => 'Admin token', 'ja' => '管理用トークン'],
        'login_wrong' => ['en' => 'Wrong token.', 'ja' => 'トークンが違います。'],
        'login_wait' => ['en' => 'Too many failed attempts. Wait 10 minutes.', 'ja' => '失敗が多すぎます。10分待ってください。'],
        'logout' => ['en' => 'Log out', 'ja' => 'ログアウト'],
        'checks' => ['en' => '1. What this host allows', 'ja' => '1. このサーバーでできること'],
        'c_config' => ['en' => 'config.php', 'ja' => 'config.php'],
        'c_config_ok' => ['en' => 'Read without errors.', 'ja' => 'エラーなく読み込めました。'],
        'c_protect' => ['en' => 'imagenext/.htaccess', 'ja' => 'imagenext/.htaccess'],
        'c_protect_ok' => ['en' => 'Present: only imagenext.php and the variants are reachable.', 'ja' => 'あります。imagenext.php と次世代版だけにアクセスできます。'],
        'c_protect_bad' => [
            'en' => 'Missing. Upload imagenext/.htaccess from the zip (some FTP clients hide files starting with a dot: turn on "show hidden files"). Without it .state/ (the log, the records) can be downloaded.',
            'ja' => 'ありません。zip の imagenext/.htaccess をアップロードしてください（FTP ソフトによってはドットで始まるファイルを隠します。「隠しファイルを表示」を有効にします）。これが無いと .state/（ログ・記録）をダウンロードできてしまいます。',
        ],
        'c_dir' => ['en' => 'Folder %s', 'ja' => 'フォルダ %s'],
        'c_dir_ok' => ['en' => 'PHP can write it.', 'ja' => 'PHP から書き込めます。'],
        'c_dir_bad' => [
            'en' => 'PHP cannot create or write it. Create the folder with your FTP client and give PHP write permission: 0755 where PHP runs as your account (most shared hosts). Where it runs as another user, ask the host how to let it write; avoid 0777, which lets every account on the server change the settings.',
            'ja' => 'PHP から作成・書き込みができません。FTP ソフトでフォルダを作り、PHP が書き込めるようにしてください。PHP があなたのアカウントで動くサーバー（多くの共用サーバー）では 0755 です。別のユーザーで動くサーバーでは、書き込ませる方法をサーバーの会社に確かめてください。0777 は、同じサーバーのすべてのアカウントが設定を書き換えられるので避けてください。',
        ],
        'c_dir_world' => [
            'en' => 'Every account on this server can write it (mode %s): another user could change the settings. Remove write permission for others (0755, or 0775 with a shared group).',
            'ja' => 'このサーバーのすべてのアカウントが書き込めます（モード %s）。ほかの利用者が設定を書き換えられるので、ほかのユーザーの書き込み権限を外してください（0755。グループで共有するなら 0775）。',
        ],
        'c_exec' => ['en' => 'Starting programs from PHP', 'ja' => 'PHP からプログラムを起動'],
        'c_exec_ok' => ['en' => 'Allowed (%s). Images are converted right after their first request.', 'ja' => '可能です（%s）。画像は最初のリクエストの直後に変換されます。'],
        'c_exec_bad' => [
            'en' => 'Not allowed: proc_open, exec, shell_exec and popen are disabled. Convert with cron (below) or a CGI script with a web cron, and set \'background\' => \'off\'.',
            'ja' => '許可されていません（proc_open・exec・shell_exec・popen が無効）。cron（下記）か、CGI スクリプトと Web cron で変換し、\'background\' => \'off\' にしてください。',
        ],
        'c_bin' => ['en' => 'The bundled converter', 'ja' => '同梱の変換プログラム'],
        'bin_missing' => [
            'en' => 'No imagenext-batch for this host (%s) in imagenext/bin/. Supported: linux-amd64, linux-arm64, freebsd-amd64.',
            'ja' => 'このサーバー（%s）向けの imagenext-batch が imagenext/bin/ にありません。対応: linux-amd64・linux-arm64・freebsd-amd64。',
        ],
        'c_bin_noexec' => [
            'en' => '%s is not executable, and PHP could not change that. Set its permission to 0755 (755) with your FTP client.',
            'ja' => '%s に実行権限がなく、PHP から付けられませんでした。FTP ソフトでパーミッションを 0755（755）にしてください。',
        ],
        'c_bin_untested' => ['en' => '%s is executable, but PHP cannot start it here.', 'ja' => '%s は実行可能ですが、ここでは PHP から起動できません。'],
        'c_bin_fail' => [
            'en' => '%s does not run: %s. Upload it again in binary mode (not ASCII), with permission 0755. If it still fails, the host forbids running uploaded programs (noexec): use the CGI example or another form.',
            'ja' => '%s が動きません：%s。バイナリモード（ASCII ではなく）でアップロードし直し、パーミッションを 0755 にしてください。それでも動かない場合、サーバーがアップロードしたプログラムの実行を禁止しています（noexec）。CGI の例か別の形態を使ってください。',
        ],
        'c_ob_none' => ['en' => 'Not set.', 'ja' => '設定されていません。'],
        'c_ob_bad' => ['en' => 'Set to %s, which does not include imagenext/. Add it, or ask the host.', 'ja' => '%s に設定されていて imagenext/ を含みません。追加するか、サーバー会社に相談してください。'],
        'c_after' => ['en' => 'Converting after the response', 'ja' => '応答のあとの変換'],
        'c_after_fcgi' => ['en' => 'The response is finished first (FastCGI / LiteSpeed).', 'ja' => '応答を先に終えます（FastCGI / LiteSpeed）。'],
        'c_after_flush' => ['en' => 'The response is flushed, then the converter starts.', 'ja' => '応答を送り出してから変換プログラムを起動します。'],
        'c_bg_off' => ['en' => "'background' => 'off': nothing is converted after requests. Use cron or Convert now.", 'ja' => "'background' => 'off' のため、リクエストのあとには変換しません。cron か「今すぐ変換」を使います。"],
        'c_disk' => ['en' => 'Free space', 'ja' => '空き容量'],
        'c_disk_low' => ['en' => '%s free, below min_free (%s): nothing is converted.', 'ja' => '空きが %s で min_free（%s）を下回っています。変換しません。'],
        'rules' => ['en' => '2. Add the rules', 'ja' => '2. ルールを追加する'],
        'rules_intro' => [
            'en' => 'Paste this block at the top of %s (create the file if there is none), above the rules of WordPress or another CMS:',
            'ja' => 'このブロックを %s の先頭（ファイルが無ければ作成）、WordPress などの CMS のルールより上に貼り付けてください：',
        ],
        'rules_ok' => ['en' => 'The block is in place and up to date.', 'ja' => 'ブロックは貼り付け済みで、最新です。'],
        'rules_missing' => ['en' => 'The block is not in that file yet.', 'ja' => 'そのファイルにはまだブロックがありません。'],
        'rules_outdated' => ['en' => 'The block in that file differs from this one (settings changed?): replace it.', 'ja' => 'ファイルのブロックがこれと違います（設定を変えましたか？）。置き換えてください。'],
        'rules_below' => ['en' => 'The block is below other rewrite rules: move it to the top. Only rules that refuse ([F], [G], such as hotlink protection) may stay above it.', 'ja' => 'ブロックがほかの書き換えルールより下にあります。先頭へ移してください。上に残してよいのは、拒否するだけのルール（[F]・[G]。ホットリンク防止など）だけです。'],
        'rules_none' => ['en' => "cache_dir is not inside the site, so Apache cannot serve the variants with 'serve' => 'direct'. Keep cache_dir inside the document root, or use 'serve' => 'php'.", 'ja' => "cache_dir がサイトの中に無いため、'serve' => 'direct' では Apache が次世代版を配信できません。cache_dir はドキュメントルートの中に置くか、'serve' => 'php' にしてください。"],
        'copy' => ['en' => 'Copy', 'ja' => 'コピー'],
        'copied' => ['en' => 'Copied', 'ja' => 'コピーしました'],
        'convert' => ['en' => '3. Convert the existing images', 'ja' => '3. 既存の画像を変換する'],
        'convert_intro' => [
            'en' => 'New images are converted on their first request. Convert now converts every image now, in slices of %s, until done. It also picks up originals replaced under the same name.',
            'ja' => '新しい画像は最初のリクエストで変換されます。「今すぐ変換」は全部の画像を %s ずつ区切って最後まで変換します。同じ名前で差し替えたオリジナルもここで変換し直します。',
        ],
        'convert_now' => ['en' => 'Convert now', 'ja' => '今すぐ変換'],
        'rebuilding' => [
            'en' => 'Rebuilding the cache after a change of the conversion settings: %d of %d images done. Originals are served until each image is converted again.',
            'ja' => '変換の設定が変わったため、キャッシュを作り直しています：%d / %d 枚。変換し直すまで、その画像はオリジナルを配信します。',
        ],
        'rebuilding_unknown' => [
            'en' => 'Rebuilding the cache after a change of the conversion settings. Originals are served until each image is converted again.',
            'ja' => '変換の設定が変わったため、キャッシュを作り直しています。変換し直すまで、その画像はオリジナルを配信します。',
        ],
        'settings_checking' => [
            'en' => 'config.php changed: the converter is checking whether the conversion settings changed (reload in a moment).',
            'ja' => 'config.php が変わりました。変換の設定が変わったかを変換プログラムが確かめています（少し待って再読み込みしてください）。',
        ],
        'settings_convert_now' => [
            'en' => 'config.php changed, and images cannot be converted after requests here: click Convert now (it rebuilds the cache if the conversion settings changed).',
            'ja' => 'config.php が変わりました。このサーバーではリクエストのあとに変換できないため、「今すぐ変換」を押してください（変換の設定が変わっていればキャッシュを作り直します）。',
        ],
        'convert_running' => ['en' => 'Converting… keep this page open.', 'ja' => '変換中…このページを開いたままにしてください。'],
        'convert_done' => ['en' => 'Done.', 'ja' => '完了しました。'],
        'convert_busy' => ['en' => 'Another conversion is running; retrying in 10 seconds…', 'ja' => '別の変換が動いています。10秒後に再試行します…'],
        'convert_failed' => ['en' => 'Stopped with an error (exit %s).', 'ja' => 'エラーで止まりました（終了コード %s）。'],
        'no_exec' => ['en' => 'PHP may not start programs on this host. Use cron.', 'ja' => 'このサーバーでは PHP からプログラムを起動できません。cron を使ってください。'],
        'disk_low_text' => ['en' => 'Free space is below min_free: nothing is converted.', 'ja' => '空き容量が min_free を下回っているため変換しません。'],
        'cron' => ['en' => 'With cron (recommended when the host has it; it also picks up replaced originals):', 'ja' => 'cron があるサーバーでは（推奨。差し替えたオリジナルも変換し直します）：'],
        'test' => ['en' => '4. Test from this browser', 'ja' => '4. このブラウザで確かめる'],
        'test_run' => ['en' => 'Run the test', 'ja' => 'テストする'],
        'test_none' => ['en' => 'No variant yet: convert first, then test.', 'ja' => 'まだ次世代版がありません。変換してからテストしてください。'],
        'test_image' => ['en' => 'An image with a variant', 'ja' => '次世代版がある画像'],
        'test_protect' => ['en' => 'Protected files are not served', 'ja' => '保護されたファイルが配信されない'],
        'status_link' => ['en' => 'Status', 'ja' => '状況'],
        'setup_link' => ['en' => 'Setup', 'ja' => 'セットアップ'],
        'status_counts' => ['en' => 'Counts and savings', 'ja' => '件数と削減量'],
        'status_log' => ['en' => 'Last log lines', 'ja' => 'ログの最後の行'],
        'status_stderr' => ['en' => 'Converter errors (stderr)', 'ja' => '変換プログラムのエラー出力'],
        'status_suspended' => ['en' => 'Conversions are suspended: free space is below min_free.', 'ja' => '空き容量が min_free を下回っているため、変換を止めています。'],
        'status_free' => ['en' => 'Free space: %s (min_free %s).', 'ja' => '空き容量: %s（min_free %s）。'],
        'status_nobin' => ['en' => 'The converter cannot run here, so counts are not available.', 'ja' => 'ここでは変換プログラムを実行できないため、件数は表示できません。'],
        'replaced' => [
            'en' => "'serve' => 'direct': replaced an image but kept the same file name? Apache keeps sending the old variant until Convert now, or cron, converts it again. With 'serve' => 'php' (the default) the next request picks it up.",
            'ja' => "'serve' => 'direct' のため、画像を同じファイル名で差し替えた場合、「今すぐ変換」か cron で変換し直すまで Apache は古い次世代版を返し続けます。'serve' => 'php'（既定）なら次のリクエストで反映します。",
        ],
        'c_serve' => ['en' => 'Serving (serve)', 'ja' => '配信（serve）'],
        'c_serve_php' => [
            'en' => "php: every image request runs imagenext.php, which compares each original with its variant, so an image replaced under the same name is converted again on its next request. Each image request runs PHP: on a host with a low limit of PHP processes, choose 'direct'.",
            'ja' => "php: 画像のリクエストはすべて imagenext.php が受け、オリジナルと次世代版を比べます。同じ名前で差し替えた画像も次のリクエストで変換し直します。画像のリクエストごとに PHP が動くので、PHP の同時実行数の制限が低いサーバーでは 'direct' にしてください。",
        ],
        'c_serve_direct' => [
            'en' => 'direct: Apache sends existing variants without PHP. An image replaced under the same name keeps its old variant until Convert now or cron converts it again.',
            'ja' => 'direct: 既存の次世代版は PHP を使わずに Apache が返します。同じ名前で差し替えた画像は、「今すぐ変換」か cron で変換し直すまで古い次世代版のままです。',
        ],
    ];
}

function inx_h($s)
{
    return htmlspecialchars((string) $s, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
}

function inx_page_head($title, $script, $nav = true)
{
    header('Content-Type: text/html; charset=utf-8');
    $l = inx_lang();
    echo '<!doctype html><html lang="' . $l . '"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">';
    echo '<meta name="robots" content="noindex"><title>' . inx_h($title) . '</title><style>';
    echo 'body{font:15px/1.6 system-ui,-apple-system,"Segoe UI","Hiragino Sans","Noto Sans JP",sans-serif;max-width:900px;margin:2rem auto;padding:0 1rem;color:#1d2433}';
    echo 'h1{font-size:1.5rem}h2{font-size:1.15rem;margin-top:2rem;border-bottom:1px solid #dde;padding-bottom:.3rem}';
    echo 'table{border-collapse:collapse;width:100%}td{border-top:1px solid #eef;padding:.4rem .5rem;vertical-align:top}td:first-child{width:1.5rem}';
    echo '.ok{color:#137333}.warn{color:#b06000}.bad{color:#c5221f}pre,textarea{font:12px/1.45 ui-monospace,Menlo,Consolas,monospace;background:#f5f6f8;border:1px solid #dde;border-radius:6px;padding:.6rem;white-space:pre-wrap;word-break:break-all}';
    echo 'textarea{width:100%;box-sizing:border-box;height:24rem}button{font:inherit;padding:.4rem 1rem;border-radius:6px;border:1px solid #1a56db;background:#1a56db;color:#fff;cursor:pointer}';
    echo 'button:disabled{opacity:.5}input[type=password]{font:inherit;padding:.4rem;width:24rem;max-width:100%}.note{background:#fff8e1;border:1px solid #f0d58c;border-radius:6px;padding:.6rem .8rem}';
    echo 'nav{float:right}nav a{margin-left:1rem}code{background:#f5f6f8;padding:0 .2rem;border-radius:3px}</style></head><body>';
    if ($nav) {
        $other = inx_lang() === 'ja' ? 'en' : 'ja';
        $q = isset($_GET['status']) ? 'status' : 'setup';
        echo '<nav><a href="' . inx_h($script) . '?setup">' . inx_t('setup_link') . '</a><a href="' . inx_h($script) . '?status">' . inx_t('status_link')
            . '</a><a href="' . inx_h($script) . '?' . $q . '&amp;lang=' . $other . '">' . ($other === 'ja' ? '日本語' : 'English') . '</a><a href="'
            . inx_h($script) . '?' . $q . '&amp;logout=1">' . inx_t('logout') . '</a></nav>';
    }
    echo '<h1>' . inx_h($title) . '</h1><p><small>imagenext-php ' . INX_VERSION . ' · PHP ' . PHP_VERSION . ' · ' . inx_h(PHP_OS) . '</small></p>';
}

function inx_page_no_token(array $s, $script)
{
    $token = rtrim(strtr(base64_encode(random_bytes(32)), '+/', '-_'), '=');
    $hash = hash('sha256', $token);
    inx_page_head(inx_t('title'), $script, false);
    echo '<h2>' . inx_t('token_title') . '</h2>';
    $others = array_filter($s['errors'], function ($e) {
        return strpos($e, 'admin_token_sha256') === false;
    });
    if ($others) {
        echo '<pre class="bad">' . inx_h(implode("\n", $others)) . '</pre>';
    }
    echo '<p>' . inx_t('token_intro') . '</p><pre>' . inx_h($token) . '</pre>';
    echo '<p>' . inx_t('token_keep') . '</p><pre>' . inx_h("    'admin_token_sha256' => '$hash',") . '</pre>';
    echo '<p>' . inx_t('token_then') . '</p></body></html>';
}

function inx_page_login(array $s, $script, $page, $error)
{
    if ($error !== null) {
        http_response_code(403);
    }
    inx_page_head($page === 'status' ? inx_t('status_title') : inx_t('title'), $script, false);
    if ($error !== null) {
        echo '<p class="bad">' . inx_h($error) . '</p>';
    }
    echo '<form method="post" action="' . inx_h($script) . '?' . $page . '"><p><label>' . inx_t('token') . '<br>';
    echo '<input type="password" name="token" autocomplete="current-password" autofocus></label></p><p><button>' . inx_t('login') . '</button></p></form></body></html>';
}

function inx_page_setup(array $s, $script)
{
    $facts = [];
    $checks = inx_checks($s, $script, $facts);
    inx_page_head(inx_t('title'), $script);

    echo '<h2>' . inx_t('checks') . '</h2><table>';
    foreach ($checks as $c) {
        $mark = $c[0] === 'ok' ? '✔' : ($c[0] === 'warn' ? '!' : '✘');
        echo '<tr><td class="' . $c[0] . '">' . $mark . '</td><td><b>' . inx_h($c[1]) . '</b><br>' . nl2br(inx_h($c[2])) . '</td></tr>';
    }
    echo '</table>';

    echo '<h2>' . inx_t('rules') . '</h2>';
    $block = $s['ok'] ? inx_htaccess_block($s, $script) : null;
    if ($block === null) {
        echo '<p class="bad">' . ($s['ok'] ? inx_t('rules_none') : inx_h(implode("\n", $s['errors']))) . '</p>';
    } else {
        list($state, $file) = inx_htaccess_state($s, $block);
        echo '<p>' . inx_t('rules_intro', '<code>' . inx_h(inx_rel_display($file, $s) === $file ? $file : $file) . '</code>') . '</p>';
        $cls = $state === 'ok' ? 'ok' : ($state === 'missing' ? 'warn' : 'bad');
        echo '<p class="' . $cls . '">' . ($state === 'ok' ? '✔ ' : '! ') . inx_t('rules_' . $state) . '</p>';
        echo '<textarea id="block" readonly>' . inx_h($block) . '</textarea>';
        echo '<p><button type="button" id="copy">' . inx_t('copy') . '</button></p>';
    }

    $conf = $s['state_dir'] . '/effective.toml';
    echo '<h2>' . inx_t('convert') . '</h2><p>' . inx_t('convert_intro', INX_RUN_SLICE) . '</p>';
    echo inx_rebuild_notice($s);
    $canRun = $s['ok'] && $facts['bin_ok'];
    echo '<p><button type="button" id="run"' . ($canRun ? '' : ' disabled') . '>' . inx_t('convert_now') . '</button> <span id="runstate"></span></p>';
    echo '<pre id="runlog" hidden></pre>';
    if ($s['serve'] === 'direct') {
        echo '<p class="note">' . inx_t('replaced') . '</p>';
    }
    if ($facts['bin'] !== null) {
        echo '<p>' . inx_t('cron') . '</p><pre>' . inx_h('*/15 * * * * ' . $facts['bin'] . ' run --quiet --max-time 50s --config ' . $conf) . '</pre>';
    }

    $samples = $block !== null ? inx_samples($s, $script) : [];
    $protected = [rtrim(dirname($script), '/') . '/config.php', rtrim(dirname($script), '/') . '/.state/effective.toml'];
    $cacheUrl = inx_url_of($s['cache_dir'], $s['dir'], $script);
    echo '<h2>' . inx_t('test') . '</h2>';
    echo '<p><button type="button" id="test">' . inx_t('test_run') . '</button></p><pre id="testout" hidden></pre>';

    $js = [
        'script' => $script, 'csrf' => inx_csrf($s), 'samples' => $samples, 'protected' => $protected,
        'cache' => $cacheUrl,
        't' => [
            'running' => inx_t('convert_running'), 'done' => inx_t('convert_done'), 'busy' => inx_t('convert_busy'),
            'failed' => inx_t('convert_failed', '%s'), 'copied' => inx_t('copied'), 'none' => inx_t('test_none'),
            'image' => inx_t('test_image'), 'protect' => inx_t('test_protect'),
        ],
    ];
    echo '<script>const INX=' . json_encode($js, JSON_UNESCAPED_SLASHES | JSON_HEX_TAG | JSON_HEX_AMP | JSON_UNESCAPED_UNICODE) . ';';
    echo <<<'JS'
const $ = (id) => document.getElementById(id);
if ($('copy')) $('copy').onclick = async () => {
  const t = $('block'); t.select();
  try { await navigator.clipboard.writeText(t.value); } catch (e) { document.execCommand('copy'); }
  $('copy').textContent = INX.t.copied;
};
async function slice() {
  const body = new URLSearchParams({action: 'run', csrf: INX.csrf});
  const r = await fetch(INX.script + '?setup', {method: 'POST', body, credentials: 'same-origin'});
  return r.json();
}
$('run').onclick = async () => {
  const log = $('runlog'), st = $('runstate'); $('run').disabled = true; log.hidden = false; log.textContent = '';
  st.textContent = INX.t.running;
  for (let n = 1; ; n++) {
    let res;
    try { res = await slice(); } catch (e) { res = {code: -1, output: String(e)}; }
    log.textContent += '[' + n + '] ' + (res.output || '') + '\n';
    if (res.code === 4) continue;
    if (res.code === 3) { st.textContent = INX.t.busy; await new Promise(r => setTimeout(r, 10000)); st.textContent = INX.t.running; continue; }
    st.textContent = res.code === 0 ? INX.t.done : INX.t.failed.replace('%s', res.code);
    break;
  }
  $('run').disabled = false;
};
$('test').onclick = async () => {
  const out = $('testout'); out.hidden = false; out.textContent = '';
  let tested = false;
  for (const u of INX.samples) {
    const r = await fetch(u, {headers: {Accept: 'image/avif,image/webp,*/*'}, cache: 'no-store'});
    if (r.status === 401 || r.status === 403) continue; // a protected directory: try another image
    const ct = r.headers.get('content-type') || '', vary = r.headers.get('vary') || '';
    const ok = /image\/(webp|avif)/.test(ct);
    out.textContent += (ok ? '✔ ' : '✘ ') + INX.t.image + ': ' + u + '\n    ' + r.status + ' content-type: ' + ct + ', vary: ' + vary + '\n';
    tested = true;
    break;
  }
  if (!tested) out.textContent += '! ' + INX.t.none + '\n';
  for (const u of INX.protected) {
    const r = await fetch(u, {cache: 'no-store'});
    const body = await r.text();
    const ok = r.status >= 400 || body.trim() === '';
    out.textContent += (ok ? '✔ ' : '✘ ') + INX.t.protect + ': ' + u + ' → ' + r.status + '\n';
  }
};
</script></body></html>
JS;
}

function inx_page_status(array $s, $script)
{
    inx_page_head(inx_t('status_title'), $script);
    if (!$s['ok']) {
        echo '<pre class="bad">' . inx_h(implode("\n", $s['errors'])) . '</pre>';
    }
    $free = inx_disabled('disk_free_space') ? false : @disk_free_space(is_dir($s['cache_dir']) ? $s['cache_dir'] : $s['dir']);
    if (is_file($s['state_dir'] . '/disk.low')) {
        echo '<p class="bad">' . inx_t('status_suspended') . '</p>';
    }
    if ($free !== false) {
        echo '<p>' . inx_t('status_free', inx_bytes($free), $s['min_free'] > 0 ? inx_bytes($s['min_free']) : '0') . '</p>';
    }
    echo inx_rebuild_notice($s);
    echo '<h2>' . inx_t('status_counts') . '</h2>';
    $bin = inx_binary($s['dir'], $platform);
    $r = $s['ok'] && $bin !== null && inx_ensure_executable($bin)
        ? inx_run([$bin, 'status', '--config', $s['state_dir'] . '/effective.toml'], 30) : null;
    if ($r === null) {
        echo '<p class="warn">' . inx_t('status_nobin') . '</p>';
    } else {
        echo '<pre>' . inx_h(trim($r[1] . "\n" . $r[2])) . '</pre>';
    }
    $err = $s['state_dir'] . '/log/batch-stderr.log';
    $tail = inx_tail($err, 20);
    if ($tail !== '') {
        echo '<h2>' . inx_t('status_stderr') . '</h2><pre>' . inx_h($tail) . '</pre>';
    }
    echo '<h2>' . inx_t('status_log') . '</h2><p><small>' . inx_h($s['log']['file']) . '</small></p><pre>' . inx_h(inx_tail($s['log']['file'], 50)) . '</pre></body></html>';
}

function inx_tail($file, $lines)
{
    $size = @filesize($file);
    if (!$size) {
        return '';
    }
    $fh = @fopen($file, 'rb');
    if ($fh === false) {
        return '';
    }
    $read = min($size, 65536);
    fseek($fh, $size - $read);
    $text = (string) fread($fh, $read);
    fclose($fh);
    $all = explode("\n", rtrim($text, "\n"));
    return implode("\n", array_slice($all, -$lines));
}
