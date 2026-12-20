---
title: "コマンド"
description: "imagenext-batch のコマンド・オプション・出力・終了コードです。"
---

# コマンド

変換を行うプログラムです。ワーカーを内蔵しない形態はすべてこれを使い、どの形態でも保守に使えます。

```text
imagenext-batch <command> [--config <path> | --root <dir> [--cache <dir>] [--state <dir>]] [--json] [--quiet]
```

設定は [設定ファイル](../reference/configuration#バッチ処理と-web-サーバーが読むファイル)（既定は `/etc/imagenext/batch.toml`）から読みます。手早く試すときや cron の1行では、
`--root` だけでも動きます。
オリジナルの変化に合わせてサービスとして変換するには、代わりに [imagenext-watch](../watch/) を使ってください。

## コマンド

| コマンド | |
|---|---|
| `run` | 変換が必要なオリジナルをすべて変換し、消えたオリジナルの次世代版を削除します。 |
| `convert <path>...` | 指定したオリジナルを変換します（`root` からの相対パス、またはその中の絶対パス）。`--stdin` を付けると、パスを標準入力から読みます。 |
| `explain <url-path>` | リクエストに対する判断を表示します。例: `explain /img/a.jpg --accept image/webp` |
| `status` | 件数、削減量、リセットの要否、空き容量、変換を止めているかどうか（`min_free`）を表示します。 |
| `check` | 設定、ファイルシステム、権限と、記録の整合性を検証します。 |
| `reset` | すべての次世代版・印・記録を削除します。削除するものを示して確認を取り、検査してから削除します（[システムに変更を加えるコマンド](../reference/system-changes)）。 |
| `gen <target>` | 設定の断片を出力します: `nginx`・`htaccess`・`iis`・`systemd`（`run` のサービスとタイマー）・`admin-token`（[PHP](../php/) 用の新しいトークンと、`config.php` に書く `'admin_token_sha256' => '…',` の行） |
| `version` | パッケージの版、使っているコアと [キャッシュの構成](../operations/upgrades#キャッシュを共有する) の版、同梱のエンコーダの版を表示します。 |
| `llm` | AI エージェント向けに書いた説明（コマンド、ファイル、つまずきやすい点）を表示します。 |

## オプション

| オプション | コマンド | |
|---|---|---|
| `--config <path>` | すべて | [バッチ処理が読むファイル](../reference/configuration#バッチ処理と-web-サーバーが読むファイル) を参照。既定は `/etc/imagenext/batch.toml`。 |
| `--root <dir>` | すべて | 設定ファイルの代わりに、このドキュメントルートと既定の設定を使います。 |
| `--cache <dir>` | `--root` と一緒に | キャッシュのディレクトリ（`cache_dir`）。次世代版の置き場所です。既定は `<root>/imagenext`。 |
| `--state <dir>` | `--root` と一緒に | 状態のディレクトリ（`state_dir`）。記録とロックの置き場所です。既定は `/var/lib/imagenext/<site>/state`（[既定値](../reference/configuration#形態ごとの既定値)）。 |
| `--user <user>` | `gen systemd`、root での `run` / `convert` | ユニットの `User` / `Group`。root で `run` を実行したときに、`cache_dir`・サイトの状態のディレクトリ・書き込んだものを渡すユーザーにもなります。既定は [Web サーバーのユーザー](../reference/configuration#service-user)（`www-data`。RHEL 互換では `apache`、FreeBSD では `www`）。 |
| `--split`・`--out <dir>`・`--base <prefix>` | `gen` | [nginx](../guide/serve-nginx) と [Apache](../guide/serve-apache) のページのとおりです。`gen systemd --out <dir>` はサービスとタイマーを書き出します。 |
| `--timer` | `gen systemd` | サービスの代わりにタイマー（15分ごと）を出力します。 |
| `--max-time <期間>` | `run` | この時間を過ぎたら新しい変換を始めません（[時間の書き方](../reference/configuration#時間の書き方)：`50s`・`10m`。数値だけなら秒）。 |
| `--jobs <n>` | `run`・`convert` | `jobs` を上書きします。 |
| `--force` | `convert` | 記録が新しくても変換します。 |
| `--stdin` | `convert` | パスをコマンドラインではなく標準入力から、1行に1つずつ読みます（LF または CRLF。空行は読み飛ばし、最大 1 MiB、UTF-8）。imagenext-php は、リクエストから得たパスをコマンドの一部にしないためにこれを使います。 |
| `--accept <header>` | `explain` | 判断に使う `Accept` ヘッダー。 |
| `--web-user <user>` | `check` | `group` と `file_mode` でそのユーザーが次世代版を読めるかも確かめます（[権限](../reference/configuration#権限)）。 |
| `--yes` | `reset` | 確認を省きます。変更内容の表示と検査は行います。 |
| `--dry-run` | `reset` | 変更内容を表示して検査だけを行い、何も変更しません。 |
| `--json` | すべて | 機械で読める形式で出力します。 |
| `--quiet` | すべて | 端末にはエラーだけを出力します。`log` → `file` のログは `level` のとおりに書きます。 |

## 出力

```text
$ imagenext-batch run
converted 1,204 originals in 3m12s
  adopted 1,151   rejected 49   unsupported 0   failed 4
  412.6 MB → 118.3 MB (-71.3 %)
  pruned 3 records of removed originals
```

## 終了コード

| コード | 意味 |
|---|---|
| `0` | 成功（個々の画像が変換できなかったことはエラーにしません。`status` で確認できます）。 |
| `1` | 実行時のエラー（ファイルシステム、データベース）。 |
| `2` | 使い方または設定の誤り（別のキャッシュのディレクトリに属する状態のディレクトリ（`state.mismatch`）、ルートを読めないかキャッシュに書けないユーザーでの `gen systemd` も含む）。 |
| `3` | 別の `run`、または同じサイトの `imagenext-watch` がロックを持っている（`imagenext-watch` が動いている間、cron の `run` はすぐにこれで終わる）。 |
| `4` | `--max-time` で切り上げた。もう一度実行すると続きを行います。 |
| `5` | `reset`：何も変更していません（確認が取れなかった、または検査に失敗した）。 |

```sh
# たまった変換を、短い区切りで最後まで進める
while imagenext-batch run --max-time 50s; [ $? -eq 4 ]; do :; done
```
