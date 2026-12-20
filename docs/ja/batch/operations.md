---
title: "運用"
description: "imagenext-batch の権限、負荷、ディスクの空き、ログと監視、設定の変更、削除、トラブルシューティングです。"
---

# 運用

## 権限

一括変換は Web サーバーのユーザー（`www-data`。RHEL 互換では `apache`、FreeBSD では `www`。
[変換するユーザー](../reference/configuration#service-user)）で実行します。`cache_dir` と状態のディレクトリに書き込み、
書いたものを所有し、Web サーバーは次世代版を自分のファイルとして読みます。次世代版は `file_mode`（既定値 `0644`）、
ディレクトリは `dir_mode`（既定値 `0755`）で書き、cron やシェルの umask には左右されません。

root で実行すると（最初の実行や、root で動くデプロイのスクリプト）、`cache_dir` と状態のディレクトリを作り、書いたもの
すべてとともに Web サーバーのユーザー（または `--user <name>`）に渡します。これで、以後のそのユーザーでの実行が続けられます。
`check` は何も作らず、何も変更しません。root で実行するときは、root が所有し、グループやほかのユーザーが書き込めない
設定ファイルだけを読みます（それ以外は終了コード 2）。モジュールの `effective.toml` のように Web サーバーのユーザーが
書き換えられるファイルは、`sudo -u www-data imagenext-batch …` で使ってください。

ほかのユーザー（デプロイ用のユーザーなど）が実行する場合だけ、共有の `group`（キャッシュのディレクトリには setgid も
付きます）と、必要ならより厳しいモードを設定します。

```toml
group = "www-data"
file_mode = "0640"
dir_mode = "0750"
```

```sh
sudo -u deploy imagenext-batch check --web-user www-data
```

ユーザーが `group` に属していないか、Web サーバーが次世代版を読めない設定なら、`check --web-user` はエラーになります。
状態のディレクトリは常に所有者とグループだけ（`0660` / `2770`）です。これらの設定を変えると、次の `run` が既存の
ファイルのモードとグループを直します。[権限](../reference/configuration#権限) と
[キャッシュの構成](../reference/cache-layout#権限) を参照してください。

## 負荷

最初の実行はサイト全体を変換するので、大きなサイトでは数時間かかることがあります。小さなサーバーでは `jobs = 1` のままにし、
`nice -n 10 ionice -c3` を付けて実行し（[生成する systemd のユニット](./schedule#systemd-のタイマー) も同じです）、
空いている時間帯に予約し、`--max-time` で区切って変換してください。2回目からは変わったものだけを変換します。
[cron とデプロイ](./schedule) と [負荷を抑える](../operations/#負荷を抑える) を参照してください。

## ディスクの空き

一括変換は、開始時と画像を変換する前に、`cache_dir` のあるファイルシステムの空きを確かめます。`min_free`
（既定値 `"1GB"`、[サイズの書き方](../reference/configuration#サイズの書き方)）を下回ると変換を止め、`disk.low` を
記録します。その間はオリジナルを配信します。`status` は空き容量を表示します。

## ログと監視

ログは標準エラー出力に、結果は標準出力に出します（機械で読むなら `--json`）。cron で動かす場合は、標準エラー
出力をリダイレクトするか `log` → `file` を設定してください。イベントと形式は [ログ](../reference/logging) を参照
してください。

```sh
imagenext-batch status            # 件数、削減量、リセットの要否
imagenext-batch explain /img/a.jpg --accept 'image/avif,image/webp'
```

監視のために設定する機能はありません。ログでは `convert.failed`・`disk.low`・`state.mismatch` に注意してください。
スクリプトで確かめたいときは、`imagenext-batch status --json` が最後の実行の日時、失敗、未変換の数、空き容量、変換を
止めているかどうかを返します。[ログと監視](../operations/#ログと監視) を参照してください。

キャッシュと状態のディレクトリはいつでも作り直せます。バックアップの対象から外してください。

## 設定を変えたあと

[変換の設定](../reference/configuration#リセットが必要な設定)を変えたら、`imagenext-batch reset`、`run` のやり直し、Web サーバーの規則の生成し直しが必要
です。[更新とリセット](../operations/upgrades) を参照してください。

## 削除

次の順に外します。Web サーバーの規則（外したら Web サーバーを再読み込み）、cron の行かタイマー、最後に `cache_dir` と
状態のディレクトリです（`imagenext-batch reset` は自分が作ったものを削除します）。[削除](../guide/install#削除) を
参照してください。

## トラブルシューティング

| 症状 | 原因 |
|---|---|
| 終了コード `2` | 設定の誤り。`imagenext-batch check` がどの項目かを示します |
| 終了コード `3` | 別の `run` がロックを持っています（cron の実行と手動の実行が重なった）。または同じサイトで `imagenext-watch` が動いています（その場合、一括変換は不要です） |
| `unsupported file system` | キャッシュが NFS・SMB にあります。ローカルのディレクトリを使ってください |
| `rejected` が多い | よく圧縮された画像や小さな画像では想定どおりです。[変換の方針](../guide/policies) を参照してください |
| デプロイのあとに古い画像が出る | デプロイのあと、一括変換が動いていません |
| デプロイのあとオリジナルばかり返る | デプロイが `<root>/imagenext` を削除しました（[キャッシュを消すデプロイ](./schedule#キャッシュを消すデプロイ)） |
| Web サーバーが次世代版に `403` を返す | `group` / `file_mode` では読めません。`imagenext-batch check --web-user www-data` で確かめてください |
| ログに `disk.low` が出る | 空きが `min_free` より少なくなっています（[ディスクの空き](#ディスクの空き)） |

Web サーバーに固有の問題は [nginx](../guide/serve-nginx)・[Apache](../guide/serve-apache)・[IIS](../guide/serve-iis) のページに、ほかは共通の
[トラブルシューティング](../operations/troubleshooting) にあります。
