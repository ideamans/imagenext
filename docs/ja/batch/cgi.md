---
title: "CGI と Web cron（作例）"
description: "cron のないホスティングで、Web cron サービスから自作の CGI スクリプトを呼んで imagenext-batch を動かす作例です。"
---

# CGI と Web cron（作例）

CGI は使えるものの cron がないホスティングでは、Web cron サービス（cron-job.org、EasyCron など）が数分おきに
CGI スクリプトを呼び、スクリプトが時間を区切って一括変換を実行する方法があります。ホスティングごとに CGI の
設定が違いすぎるため、image/next はこのスクリプトを提供しません。以下は、手直しして使うための小さな作例です。

## スクリプト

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

- `imagenext-batch`（静的リンクの Linux バイナリ）と `batch.toml` は、ホスティングが許せばドキュメントルートの
  **外** に置いてください。置けない場合は `.htaccess` でアクセスを拒否してください。
- `batch.toml` には `state_dir` を設定してください（例: `/home/you/imagenext/state`）。`/var/lib/imagenext/<site>` は
  作れず、CGI のスクリプトは `HOME` なしで動くことがあるため、`~/.local/state` の下への切り替えに頼らないでください。
- スクリプトは改行を LF のまま、パーミッション `0755` で保存します。ホスティングによっては `cgi-bin` に置く必要が
  あり、`AddHandler cgi-script .cgi` と `Options +ExecCGI` が必要なこともあります。
- `--max-time 25s` で、一般的な CGI の時間制限に収めます。終了コードは [コマンド](./cli) を参照してください。

## トークン

サーバーに保存するのはハッシュだけです。アクセスログに残らないよう、トークンはリクエストヘッダーで送るのを
推奨します。Web cron サービスがヘッダーを設定できない場合は `QUERY_STRING` から読むように変えてください
（その場合、トークンはアクセスログに残ります）。

## Web cron の設定

5〜15分ごとです。最初の数回で既存の画像を区切って変換し（`202`）、以後は新しい画像と変わった画像を処理して、
1秒ほどで応答します。

## 配信の規則

次世代版は、生成した `.htaccess` の規則で配信します：[Apache（.htaccess）](../guide/serve-apache)

::: warning 責任について
このスクリプトは、リクエストに応じてサーバー上でプログラムを実行します。トークンを秘密に保ち、何かをする前に
必ず照合し、バイナリと設定ファイルは Web から届かない場所に置いてください。
:::
