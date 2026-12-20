---
title: 本番での運用
description: 本番環境での image/next の変換の予約、権限、負荷、空き容量、監視、複数のサーバー、バックアップです。
---

# 本番での運用

## 変換の予約

| 形態 | 変換するもの | 予約 |
|---|---|---|
| [監視サービス](../watch/operations) ＋ [nginx](../guide/serve-nginx)、[Apache](../guide/serve-apache)、[IIS](../guide/serve-iis) | `imagenext-watch`。オリジナルが変わった数秒後 | 自身の棚卸し（`inventory`、既定は毎日。FreeBSD では1時間ごと）。cron は不要 |
| [バッチ処理](../batch/schedule) ＋ 同じ規則 | `imagenext-batch run` | デプロイのたびと、5〜30分ごと |
| [PHP](../php/operations) | 同梱の `imagenext-batch`（応答のあとに起動）、または cron の `run` | cron を使う場合は5〜15分ごと |
| [Web サーバー](../server/operations) | 内蔵（応答のあと） | 不要（掃除のために夜間の `run` を入れてもよい） |
| [Apache モジュール](../apache-module/operations)、[nginx モジュール](../nginx-module/operations) | 同梱の変換プログラム（応答のあとに起動） | 不要 |

変換するものがない実行は、ファイルを `stat` するだけです。大きなサイトでも軽く済みます。

## 権限

image/next は Web サーバーのユーザー（Debian・Ubuntu は `www-data`、RHEL 互換は `apache`、FreeBSD は `www`）で動きます。
`imagenext-watch` と `imagenext-server` のユニット、cron から実行するバッチ処理、モジュールのいずれもそうです。書き込む
もののモードは、cron・systemd・シェルの umask にかかわらず `file_mode` / `dir_mode`（既定は一般的な公開ファイルと同じ
`0644` / `0755`）になり、Web サーバーは自分のファイルとして読みます。image/next 専用の `imagenext` ユーザーはなく、
設定することもありません。RHEL 互換の OS で nginx を使う場合など、別のユーザーにするときは
[変換するユーザー](../reference/configuration#service-user)を参照してください。

ほかのユーザーが変換する場合（デプロイ用のユーザーが `imagenext-batch` を実行する場合など）だけ、共有のグループを通して
Web サーバーが次世代版を読めるようにします。

```toml
group = "www-data"     # 変換するユーザーが属するグループ
file_mode = "0640"
dir_mode = "0750"
```

```sh
sudo -u deploy imagenext-batch check --web-user www-data
```

既存のファイルのモードとグループは、次の `run` か棚卸しで直します。キーは[設定](../reference/configuration#権限)、
形態ごとに誰が何を要るかは[キャッシュの構成](../reference/cache-layout#権限)を参照してください。SELinux の有効な RHEL
系のシステムでは、`/var/lib/imagenext` の外に置いた `cache_dir` や `state_dir` にラベルを付ける必要があります。
[インストール](../guide/install#selinux)を参照してください。

## 負荷を抑える

大きなサイトの最初の変換には数時間かかることがあります。サイトの配信と並行して動くので、負荷を抑えてください。

- `jobs = 1` は1枚ずつ変換します。小さなサーバーではこのままにしてください。大きな写真の AVIF の符号化は CPU 1つで
  数秒かかることがあり、WebP はその数倍速く済みます。
- `imagenext-watch` のユニット（パッケージ、または `service install` が入れるもの）は `Nice=10` と
  `IOSchedulingClass=idle` で動きます。cron から実行する `imagenext-batch` も同じようにします
  （`nice -n 10 ionice -c3 imagenext-batch run`）。必要なら `--max-time` で区切ります。
- 棚卸しはファイルの日時を比べて、変わったものだけを変換します。キャッシュが揃ったあとは、起動時（再起動のあとなど）の
  棚卸しは軽く済みます。定期の `inventory` は利用の少ない時間帯にしてください。
- ディスク：次世代版は通常、オリジナルの 25〜50% の大きさです。

## 空き容量

`cache_dir` のあるファイルシステムの空き容量が `min_free`（既定 `"1GB"`）を下回っている間は変換を止め、オリジナルを
配信します。ログには `disk.low`、容量が戻ると `disk.ok` を出します。`status` は空き容量と、変換を止めているかどうかを
表示します。[設定](../reference/configuration#処理)を参照してください。

## ログと監視

イベント・形式・出力先は [ログ](../reference/logging) を参照してください。image/next に専用の監視機能はありません。
次のような簡単な方法で見守ってください。

- systemd では、`Restart=on-failure` によって `imagenext-watch` と `imagenext-server` が止まっても再起動します。FreeBSD では
  rc.d のスクリプトが `daemon(8) -r` で起動するので、同じように再起動します。
- ログの `convert.failed`・`disk.low`・`watch.limit`・`watch.overflow`・`state.mismatch` を確認します。失敗はオリジナルの
  パス付きで記録します。
- スクリプトで確かめるには `status --json` を使います。最後の棚卸しの日時、失敗の件数、未変換の画像の数、空き容量、
  変換を止めているかどうかを返します。
- モジュールは、記録のデータベースのエラーを Web サーバーのエラーログに出します。配信はファイルによる判断で続きますが
  精度が下がるので、原因（権限、`records_max_readers`）を直すかリセットしてください。

## 複数のサーバー

ロードバランサーの後ろに並べた複数の Web サーバーには、image/next の機能としては対応していません。サーバーごとに
自分のキャッシュへ変換するか、次世代版の配布をご自身で組んでください。キャッシュは各サーバーのローカルの
ファイルシステムに置きます。

## バックアップ

`cache_dir` と `state_dir` はオリジナルからいつでも作り直せます。バックアップの対象から外してください。復元したあとは、
次の `run` か棚卸し（ほかの形態ではリクエスト）で変換し直します。

## image/next の削除

Web サーバーの規則、サービス、ディレクトリの順に削除します。[インストール](../guide/install#削除)を参照してください。
