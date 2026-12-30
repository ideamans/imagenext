---
title: ログ
description: image/next が何をどの形式でログに出すか、形態ごとの出力先、意図して記録しないものです。
---

# ログ

どの形態も、同じ **イベント** を同じ **項目** で記録します。違うのは出力先だけです。リクエストは Web サーバーの
アクセスログにすでに残るので、image/next は既定では記録し直しません。代わりに、判断の結果をそのアクセスログに
加えられるようにします。

## 出力先

| 形態 | 既定の出力先 | 補足 |
|---|---|---|
| `imagenext-batch` | 標準エラー出力 | コマンドの結果は標準出力、ログは標準エラー出力 |
| `imagenext-watch`、`imagenext-server` | 標準エラー出力（systemd では journald。FreeBSD では rc.d のスクリプトが `/var/log/imagenext-watch.log` / `imagenext-server.log` に書き、`newsyslog` がローテーションする） | Windows のサービスには標準エラー出力がないので `file` を設定する |
| Apache・nginx モジュールと同梱の変換プログラム | Web サーバーのエラーログ | レベルを Apache・nginx のレベルに対応させる |
| PHP | `imagenext/.state/log/imagenext.log`（状態のディレクトリの中） | image/next がローテーションする（レンタルサーバーには logrotate がないため） |

```toml
[log]
level = "info"        # error | warn | info | debug
format = "text"       # text | json（JSON Lines）
file = ""             # 空なら形態ごとの既定の出力先。パスも指定できる
max_size_mb = 10      # file のローテーション（PHP、または指定した場合）
keep = 5              # 残すローテーション済みのファイルの数
```

これは TOML（監視サービス・バッチ処理・Web サーバー）での `[log]` の表です。ほかの形態は同じキーをそれぞれの書き方で書きます
（[設定](./configuration#形態ごとの書き方)）。Apache モジュールは `ImageNextLog…` ディレクティブ（`ImageNextLogLevel debug`）、
nginx モジュールは入れ子のブロック（`imagenext { }` の中の `log { level debug; }`）、PHP は入れ子の配列
（`'log' => ['level' => 'debug']`）です。

## 形式

人が読むための `text`:

```text
2026-11-29T10:12:03Z INFO  convert.done  img/photo.jpg webp=adopted 175094→28802 (-83.6%) 412ms notes=ExifDropped,IccKept
2026-11-29T10:12:04Z WARN  convert.failed img/broken.png webp=failed "decode failed: PNG: invalid signature"
```

1つのイベントは必ず1行です。パスやメッセージ（リクエストやファイル名に由来します）に含まれる制御文字や双方向テキストの制御文字はエスケープして
（`\n`、`\r`、`\t`、`\u{1b}`、`\u{202e}`）書き出すため、細工したファイル名や URL でログの行を偽造することはできません。

収集ツールのための `json`（1行に1つのオブジェクト）:

```json
{"ts":"2026-11-29T10:12:03Z","level":"info","event":"convert.done","form":"batch","path":"img/photo.jpg","format":"webp","outcome":"adopted","bytes_before":175094,"bytes_after":28802,"ms":412,"notes":["ExifDropped","IccKept"]}
```

## イベント

| イベント | レベル | 記録するとき |
|---|---|---|
| `convert.done` | info | オリジナルを変換した（形式ごとに1行） |
| `convert.failed` | warn | コーデックが失敗した、またはオリジナルを読めなかった。`given up: …` は、変換中にプロセスが3回終了したことを表す（[トラブルシューティング](../operations/troubleshooting#given-up)） |
| `convert.retry` | debug | 次世代版を置き換えられなかった（Windows：IIS やウイルス対策ソフトが開いている）。数秒の間に数回やり直し、だめなら `convert.failed` を記録して次のリクエストか棚卸しに任せる |
| `convert.changed` | info | 変換中にオリジナルが変わった。何も記録していない |
| `convert.unchanged` | debug | デプロイが同じ内容のオリジナルを書き直した。変換せず次世代版の時刻を合わせた（[記録](./records#deploys)） |
| `restamp.sweep` | info | モジュールか PHP の変換プログラムが、デプロイで書き直されたオリジナルを見つけ、ほかのすべての時刻を1回で合わせた（`restamped`、変換が要る `unconverted`、`ms`） |
| `run.start`、`run.summary` | info | `imagenext-batch run` と `imagenext-watch` の棚卸しの開始と終了（件数、バイト数、所要時間、`incomplete`。`trigger`: `run`・`start`・`schedule`・`overflow`・`burst`） |
| `prune` | info | 消えたオリジナルの記録と次世代版を削除した |
| `config.stale` | warn | キャッシュが別の変換の設定で作られている（起動時に記録。`imagenext-watch`・モジュールの変換プログラム・PHP はこのあとキャッシュをリセットする。PHP は確認に失敗した理由もここに記録し、5 分ごとに再試行する） |
| `convert.spawn_failed` | error | PHP かモジュールが同梱の変換プログラムを起動できなかった |
| `config.error` | error | PHP：`config.php` を読めないか、誤った設定がある。オリジナルをそのまま配信する |
| `convert.busy` | debug | 変換の空きがなかった。あとのリクエストで変換する |
| `store.error` | error | 記録のデータベースが失敗した。判断はファイルに切り替わる |
| `cache.layout` | error | キャッシュの構成がこのパッケージの知らない版。オリジナルを配信し、変換しない |
| `state.mismatch` | error | 状態のディレクトリが別のキャッシュのディレクトリのもの。使わずに終わり、揃えるべき設定を示す |
| `disk.low` | warn | `cache_dir` のあるファイルシステムの空き容量が `min_free` を下回った。変換を止め、オリジナルを配信する（1回だけ記録） |
| `disk.ok` | info | 空き容量が `min_free` を上回った。変換を再開する |
| `lock.stale` | warn | 5分更新のないロック、またはプロセスがもう存在しないロックを引き継いだ（[ロック](./cache-layout#ロック)） |
| `fs.error` | error | 次世代版を書き込めなかった、または削除できなかった |
| `path.rejected` | debug | リクエストのパスが不正だった（`..`、制御文字） |
| `serve.decision` | debug | 常駐プログラムのみ。リクエストごとに1行（`level = "debug"` のときだけ） |
| `start`、`stop` | info | `imagenext-server` と `imagenext-watch` の起動と停止（版、設定ファイル） |
| `watch.overflow` | warn | `imagenext-watch` が変更の通知を取りこぼした。すぐに棚卸しを行う |
| `watch.limit` | warn | `imagenext-watch` があるディレクトリを監視できなかった（Linux: `fs.inotify.max_user_watches`）。棚卸しで補う |
| `watch.unsupported` | warn | ルートのファイルシステムが変更を通知しない（NFS・SMB）。棚卸しだけを行う |

同じエラーが繰り返される場合（リクエストのたびに起きるデータベースのエラーなど）は、1分に1回、件数を付けて
記録します。設定の誤りでログがあふれることはありません。

## 項目

| 項目 | |
|---|---|
| `ts` | RFC 3339 形式、UTC |
| `level`、`event`、`form` | `form` は `watch`（`imagenext-watch`）・`batch`・`server`・`php`・`apache`・`nginx` |
| `path` | オリジナルの `root` からの相対パス |
| `format`、`outcome` | `webp` / `avif`。`adopted`・`rejected`・`unsupported`・`failed` |
| `bytes_before`、`bytes_after`、`ms` | サイズと変換にかかった時間 |
| `reason` | `convert.done`：形式が対象外になった理由。`smallest` で残さなかった AVIF には `larger than the webp` |
| `notes` | [記録と結果](./records#注記) を参照 |
| `error` | エラーのメッセージ |
| `request_id` | 常駐プログラムのみ。受け取った `X-Request-Id` |

## アクセスログに判断を加える

すでにあるアクセスログに、image/next の判断を加えます。

| 形態 | |
|---|---|
| nginx モジュール | `$imagenext`（`variant-webp`・`variant-avif`・`original`・`original-converting`・`pass`） |
| Apache モジュール | `%{IMAGENEXT}e` |
| 設定だけ（nginx） | クライアントが受け取れる形式は `$imagenext_webp` / `$imagenext_avif`。次世代版があったかは `$uri` と `$request_uri` の違いでわかる |
| 常駐プログラム | `debug_header = true` のときの応答ヘッダー `X-Imagenext` |

```nginx
log_format imagenext '$remote_addr "$request" $status $body_bytes_sent imagenext=$imagenext';
```

## 記録しないもの

- クライアントの IP アドレス、ユーザーエージェント、Cookie（アクセスログにはすでにあり、その扱いはサイトの方針に従う）
- 画像の中身とメタデータの値（EXIF、GPS）
