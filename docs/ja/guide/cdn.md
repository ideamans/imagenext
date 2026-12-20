---
title: CDN と Vary
description: 同じ URL で WebP と AVIF を配信するには、キャッシュが Accept ヘッダーで応答を分ける必要があります。対応する CDN と設定方法です。
---

# CDN と Vary

同じ URL が、あるブラウザには WebP を、別のブラウザには JPEG を返します。そのため、サーバーと
ブラウザの間にあるすべてのキャッシュが、リクエストの `Accept` ヘッダーで応答を分けて保持する必要が
あります。image/next は、応答が変わりうるすべての場合に `Vary: Accept` を返します。

- **ブラウザ** は `Vary` に従います。
- **CDN は `Vary: Accept` に従うか**、`Accept` をキャッシュキーに含めるよう設定する必要があります。
  そうでないと最初の応答がキャッシュされて全員に返り、古いブラウザに AVIF が届くことがあります。

::: danger 対象外
`Vary: Accept` に従うことも、`Accept` をキャッシュキーにすることもできない CDN には対応しません。
対応できるプランや CDN を使うか、応答が変わらない画像に限って [プロキシのモードの imagenext-server](../server/proxy) の
前に置いてください。
:::

## Cloudflare

- **Pro 以上:** *Vary for Images* を有効にします。
- **無料プラン:** *Vary for Images* は使えません。画像のパスについて、`Accept` ヘッダーをキャッシュキーに
  含める Cache Rule を作ります（Cache Rules の Vary は 2026年7月から全プランで使えます）。

## Amazon CloudFront

`Accept` の値はブラウザによって大きく異なり、そのままではキャッシュが細かく分かれます。エッジで正規化し
（`Accept` を `image/avif,image/webp`・`image/webp`・空のいずれかに書き換える CloudFront Function）、
そのヘッダーをキャッシュポリシーに加えます。

## その他

Fastly、Akamai をはじめ、キャッシュキーを設定できる CDN の多くで同じことができます。`*.jpg`・`*.jpeg`・
`*.png`・`*.gif` について、正規化した `Accept` をキーにしてください。

## CDN を使わない場合

設定は不要です。ブラウザと image/next が `Vary: Accept` を扱います。
