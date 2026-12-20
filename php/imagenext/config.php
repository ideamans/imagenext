<?php
// image/next for PHP: settings.
//
// 1. Open https://<your site>/imagenext/imagenext.php?setup in a browser. It suggests an admin token and the
//    admin_token_sha256 line for this file (or run `imagenext-batch gen admin-token`).
// 2. Replace the empty value below with that line's value, upload this file again, and log in with the token.
//
// Every other setting is optional. The names and values are those of
// https://imagenext.net/en/reference/configuration (written as a PHP array).
// A syntax error here does not break the site: the originals are served and ?setup shows the error.
return [
    'admin_token_sha256' => '',

    'policy' => 'webp',          // webp | avif | smallest
    // 'serve'       => 'php',            // php: every image request goes through imagenext.php, so a replaced
                                          // image is picked up on its next request; direct: Apache sends existing variants
                                          // (less PHP; replaced images wait for cron or "Convert now")
    // 'exclude'     => ['members/**'],   // protected directories: never converted
    // 'short_cache' => '5s',             // set both when a CDN sits in front
    // 'long_cache'  => '1d',
    // 'jobs'        => 1,
    // 'min_free'    => '1GB',
    // 'webp'        => ['quality' => 80],
    // 'background'  => 'auto',           // off: convert only with cron or "Convert now"
];
