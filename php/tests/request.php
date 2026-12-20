<?php
/*
 * One request through imagenext.php, for unit.php (run as a child: inx_send() ends every output buffer).
 *   php request.php '{"dir": ".../imagenext", "path": "/img/a.jpg", "server": {...}, "status": "<status --json>"}'
 * Prints JSON: {"body": <what was sent>, "calls": [[kind, args(, standard input)], ...]} (programs are not started: recorded).
 */
define('INX_TEST', true);
require __DIR__ . '/../imagenext/imagenext.php';

$spec = json_decode($argv[1], true);
$_SERVER = $spec['server'] + ['REQUEST_METHOD' => 'GET', 'REQUEST_URI' => $spec['path'], 'SCRIPT_NAME' => '/imagenext/imagenext.php'];
$calls = [];
$status = isset($spec['status']) ? $spec['status'] : '{"reset_needed": false}';
$GLOBALS['inx_exec'] = function ($kind, $args, $stdin = null) use (&$calls, $status) {
    $calls[] = $stdin === null ? [$kind, $args] : [$kind, $args, (string) file_get_contents($stdin)];
    return $kind === 'run' ? [0, $status, ''] : true;
};
$body = '';
// Print last: after imagenext.php's own shutdown function (a config.php that stops PHP).
register_shutdown_function(function () {
    register_shutdown_function(function () {
        global $body, $calls;
        ob_flush();
        fwrite(STDOUT, json_encode(['body' => $body, 'calls' => $calls]));
    });
});
// inx_send() ends the buffers, then writes with fpassthru / php://output: catch that in a buffer it cannot end.
ob_start(function ($chunk) use (&$body) {
    $body .= $chunk;
    return '';
}, 0, PHP_OUTPUT_HANDLER_STDFLAGS ^ PHP_OUTPUT_HANDLER_REMOVABLE);
if (preg_match('/^\/imagenext\/imagenext\.php\?(setup|status)/', $spec['path'], $m)) {
    $_GET[$m[1]] = '';
    inx_admin($m[1], $spec['dir']);
} elseif (strpos($spec['path'], '/imagenext/') === 0) {
    inx_main();
} else {
    inx_request($spec['dir'], '/imagenext/imagenext.php', $spec['path']);
}
