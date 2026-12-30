---
title: "運用"
description: "imagenext-server の運用：コマンドライン、サービス（systemd・rc.d・Windows）、SELinux、シグナル、ヘルスチェック、ディスクの空き、ログ、削除、トラブルシューティングです。"
---

# 運用

## コマンドライン

```text
imagenext-server [--config <path>] [--listen <addr>]
imagenext-server check | version | llm
imagenext-server prepare [--user <user>] [--dry-run]
imagenext-server service install | uninstall [--config <path>] [--user <user>] [--yes | --dry-run] [--json]
```

`--listen` は `listen` を上書きします。`--config` がなければ `IMAGENEXT_CONFIG` か `/etc/imagenext/server.toml` を
読みます（[バッチ処理と Web サーバーが読むファイル](../reference/configuration#バッチ処理と-web-サーバーが読むファイル)）。
`check` は、デーモンが動ける状態なら `0`（警告があっても）、設定が誤っていれば `2`、それ以外の理由で動けなければ `1` で
終了します。`prepare`（root で実行）はサイトのディレクトリを作り、`--user` に渡します。既定はサービス自身のユーザー
（ユニットの `User=`）、なければ Web サーバーのユーザーです。ユニットと rc.d スクリプトが起動前に実行します。

## systemd

Linux のパッケージが `imagenext-server.service` を無効の状態で導入します。Web サーバーのユーザー（`www-data`。RHEL 互換
では `apache`）で動きます。

```ini
[Service]
User=www-data
Group=www-data
ExecStartPre=+/usr/bin/imagenext-server prepare --config /etc/imagenext/server.toml
ExecStart=/usr/bin/imagenext-server --config /etc/imagenext/server.toml
Restart=on-failure
```

`ExecStartPre=+…` は、常駐プログラムの前に root の権限で動きます。サイトのディレクトリが `/var/lib/imagenext` の下になければ作り、
そのユーザーに渡します。常駐プログラム自身は root では動きません。別のユーザーで動かす場合（RHEL 互換の OS で nginx を
使う場合など）は、[変換するユーザー](../reference/configuration#service-user)を参照してください。

```sh
sudo systemctl enable --now imagenext-server
journalctl -u imagenext-server -f
```

## FreeBSD

パッケージが rc.d のスクリプト `/usr/local/etc/rc.d/imagenext_server` を無効の状態で導入し、`server.toml.sample` を
置きます。スクリプトは `daemon(8)` 経由で `www` として動かします。

```sh
cp /usr/local/etc/imagenext/server.toml.sample /usr/local/etc/imagenext/server.toml   # その後で編集する
sysrc imagenext_server_enable=YES
service imagenext_server start
tail -f /var/log/imagenext-server.log
```

`rc.conf` の `imagenext_server_*` の変数とログのローテーションは、
[FreeBSD のサービス](../reference/configuration#freebsd-services)を参照してください。

## サービスとして登録する

`service install` は、アーカイブで入れた場合と、パッケージマネージャーがプログラムだけを入れる Windows のためのものです。
Linux と FreeBSD のパッケージはサービスを含んでいます。テスト用の macOS では、`imagenext-server` をフォアグラウンドで
実行します。

```sh
sudo imagenext-server service install --config /etc/imagenext/server.toml
```

```powershell
imagenext-server service install --config C:\ProgramData\imagenext\server.toml
Start-Service imagenext-server
```

Linux では上の unit を `/etc/systemd/system/imagenext-server.service` に書きます（バイナリ自身のパスを指します）。
FreeBSD では上の rc.d のスクリプトを書き、`sysrc` で有効にします。Windows では `imagenext-server` のサービスを登録し、
`LocalService` で実行します。このアカウントに `root` の読み取りの権限を与えてください。サイトのディレクトリ（既定では
Linux で `/var/lib/imagenext/<site>/`。ほかの OS は [OS ごとの場所](../reference/configuration#per-operating-system)）は、
常駐プログラムを起動する前に管理者の権限で作られ、このアカウントに渡されます。`cache_dir` や `state_dir` をほかの場所に
した場合は、そこへの書き込みの権限を与えてください。Windows では、`service install` がサイトのディレクトリの継承した権限を外し、SYSTEM・Administrators・`LocalService` だけにします。いずれもサービスは起動しません。`service uninstall` は unit・
スクリプト・サービスを削除し、`server.toml`、キャッシュ、状態は残します。

どちらも、変更内容を示して確認を取り、すべての手順を実行できるか（管理者の権限、サービスのアカウントの権限、
同じ名前のほかのユニットやサービスがないこと）を検査してから変更します。検査に失敗すれば何も変更しません。
詳しくは[システムに変更を加えるコマンド](../reference/system-changes)を参照してください。

## SELinux

RHEL 互換のシステムでは、パッケージが `/var/lib/imagenext` にラベルを付ける SELinux のポリシーモジュールを入れます。
`cache_dir` や `state_dir` をほかの場所に移した場合は、そのディレクトリにもラベルを付けてください。

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

そこへ書き込めないとき、`imagenext-server check` は SELinux による拒否を原因の候補として示します。
[インストール](../guide/install#selinux) を参照してください。

## シグナル

| シグナル | |
|---|---|
| `SIGTERM`・`SIGINT` | 送信中の応答と実行中の変換を終えてから終了する |
| `SIGHUP` | ログファイルを開き直す |

設定の変更を反映するには再起動が必要です。

## 接続

サーバーが同時に扱う接続は4096までです。それを超えたクライアントは、どれかの接続が閉じるまで待ちます。リクエストの
ヘッダーは30秒以内に送られる必要があり、応答の受信待ちが合計60秒になるまでに 64 KB を受け取らないクライアントは
切断します。遅いクライアントが接続とファイル記述子をいつまでも占有することはありません。

4096 の接続の半分を超えて使われている間は、1つの接続元（IPv4 アドレス、または IPv6 の /64）が持てる接続を128までに制限し、
それを超える接続はすぐに閉じます。同じサーバーや社内の Web サーバーなど、ループバックとプライベートアドレスは制限しません。
CDN のアドレスは対象ですが、同時接続が2048を超えたときにだけ影響します。
ユニットは開けるファイルを65536まで許可しています
（`LimitNOFILE`）。前段の Web サーバーは、いつもどおり自身の制限を適用します。

## ヘルスチェック

`GET /_imagenext/health` は、キャッシュと記録が使える状態なら `200 ok` を、そうでなければ理由を添えて `503` を
返します。監視やリバースプロキシのヘルスチェックに使ってください。

## ディスクの空き

常駐プログラムは、画像のリクエスト100件ごとに `cache_dir` のあるファイルシステムの空きを確かめます。`min_free`
（既定値 `"1GB"`、[サイズの書き方](../reference/configuration#サイズの書き方)）を下回ると変換を始めず、オリジナル
（とすでにある次世代版）を配信し、`disk.low` を1回記録します。空きが戻ると `disk.ok` を記録します。プロキシのモードでは、
オリジナルの写しも同じディスクに置かれます（[ディスクの使用量](./proxy#ディスクの使用量)）。

## ログ

変換とエラーは標準エラー出力（journald。FreeBSD では `/var/log/imagenext-server.log`）に出します。リクエストごとの行は `log` → `level` が `"debug"` のときだけ
です。`debug_header = true` にすると、応答に判断の結果を示す `X-Imagenext` が付きます。イベントは
[ログ](../reference/logging) を参照してください。`convert.failed`・`disk.low`・`state.mismatch` に注意してください。
常駐プログラムが落ちると systemd が再起動します（`Restart=on-failure`）。FreeBSD では `daemon(8)`（ログは `/usr/local/etc/newsyslog.conf.d/imagenext-server.conf` でローテーション）が、
Windows ではサービスの回復の設定が同じことをします。キャッシュと状態のディレクトリは作り直せるので、
バックアップの対象から外してください（[バックアップ](../operations/#バックアップ)）。

## 削除

次の順に外します。Web サーバーやリバースプロキシから `imagenext-server` への転送を外して再読み込みし、サービスを止めて
削除し（`systemctl disable --now imagenext-server`。FreeBSD では `service imagenext_server stop` と
`sysrc -x imagenext_server_enable`。そのあとパッケージを削除するか、アーカイブや Windows では `imagenext-server service uninstall`）、
最後に `cache_dir` と `state_dir` を削除します。[削除](../guide/install#削除) を参照してください。

## トラブルシューティング

| 症状 | 原因 |
|---|---|
| `502 Bad Gateway` | 常駐プログラムが動いていないか、ソケットの権限が Web サーバーを拒否しています。 |
| 次世代版ができず、ログに `fs.error` や permission denied が出る | 常駐プログラムが `cache_dir` か `state_dir` に書き込めません。RHEL でディレクトリを移した場合は [SELinux](#selinux) のラベルを付けてください。 |
| オリジナルばかり返り、ログに `disk.low` が出る | 空きが `min_free` より少なくなっています（[ディスクの空き](#ディスクの空き)）。 |
| いつもオリジナルが返る | リバースプロキシが `Accept` を落としているか、一部のパスしか回していません。 |
| 差し替えた画像が古いまま | この形態では起きません。鮮度はリクエストのたびに確かめています。ブラウザや CDN のキャッシュを確かめてください。 |
| 表示できない AVIF がブラウザに届く（プロキシのモード） | CDN が `Accept` で応答を分けていません。 |
| プロキシのモードで `502` | オリジンに届かないか、`origin_host` が誤っています。 |
| オリジンで変えた画像が古いまま（プロキシのモード） | `revalidate` の範囲内です。必要なら値を短くしてください。 |

ほかの症状は共通の [トラブルシューティング](../operations/troubleshooting) を参照してください。
