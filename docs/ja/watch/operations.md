---
title: "運用"
description: "imagenext-watch の運用：サービス、権限、棚卸しと負荷、OS ごとの変更の通知、デプロイ、ディスクの空き、監視、コンテナ、設定の変更、更新、削除、トラブルシューティング。"
---

# 運用

## サービス

Linux と FreeBSD のパッケージはサービスを無効の状態で入れます。`watch.toml` を書いたら有効にしてください。パッケージも
`service install` も、自分からは何も起動しません。

```sh
sudo systemctl enable --now imagenext-watch          # Linux
```

```sh
sysrc imagenext_watch_enable=YES                     # FreeBSD
service imagenext_watch start
```

- **Linux**：パッケージは `imagenext-watch.service`（[`gen systemd`](./cli#gen-systemd) が出力するユニット）を入れます。
  Web サーバーのユーザー（`www-data`。RHEL 互換では `apache`）で、
  `ExecStart=/usr/bin/imagenext-watch --config /etc/imagenext/watch.toml`、`Nice=10`、`IOSchedulingClass=idle`、
  `Restart=on-failure` で動きます。監視を起動する前に、`ExecStartPre=+… prepare` が `cache_dir`（`<root>/imagenext`）と
  `/var/lib/imagenext` の下のサイトのディレクトリを root で作り、そのユーザーに渡します。ドキュメントルートが root の持ち物でも、
  手を加える必要はありません。
- **FreeBSD**：パッケージは rc.d のスクリプト `/usr/local/etc/rc.d/imagenext_watch` を入れます。`daemon(8)` 経由で `www` と
  して動き、`/var/log/imagenext-watch.log` にログを書きます。変数とログは
  [FreeBSD のサービス](../reference/configuration#freebsd-services)を参照してください。
- **Windows**：インストールスクリプトはプログラムだけを入れます。`service install` が `imagenext-watch` サービスを登録し、
  `LocalService` で動かします。サービスは失敗すると再起動されます。`service install` は `cache_dir` と状態のディレクトリ
  （`%ProgramData%\imagenext\<site>\state`）を作り、`LocalService` に書き込み権限を与えます（状態のディレクトリは、
  継承した権限を外し、SYSTEM・Administrators・`LocalService` だけにします）。`LocalService` にはルートの
  読み取り権限も必要です（`C:\inetpub` の下の IIS のサイトなら `Users` 経由で持っています）。
- **macOS**：サービスはありません。試すときは `imagenext-watch` をフォアグラウンドで実行します（FSEvents の通知も使えます）。

別のユーザーで動かす場合（RHEL 互換の OS で nginx を使う場合など）は、
[変換するユーザー](../reference/configuration#service-user)を参照してください。

**アーカイブの場合。** パッケージがなければ、`service install` が同じユニット（プログラム自身のパスを指す）か rc.d の
スクリプト（`sysrc` で有効にもする）を書き込みます。`service uninstall` はそれを削除し、設定、キャッシュ、状態の
ディレクトリは残します。検査、計画、`--yes` / `--dry-run` は
[システムに変更を加えるコマンド](../reference/system-changes) を参照してください。

```sh
sudo imagenext-watch service install          # 計画を示し、確認し、検査してから実行する
sudo systemctl enable --now imagenext-watch
```

```powershell
imagenext-watch service install --config C:\ProgramData\imagenext\watch.toml
Start-Service imagenext-watch
```

ユニットを自分で置く場合（アーカイブで入れて `service install` を使わない場合）は、`imagenext-watch gen systemd` が
出力します。

```sh
imagenext-watch gen systemd | sudo tee /etc/systemd/system/imagenext-watch.service
sudo systemctl daemon-reload
```

## 権限

サービスは Web サーバーのユーザーで動き、`cache_dir` と状態のディレクトリに書き込み、書いたものを所有します。Web サーバーは
次世代版を自分のファイルとして読みます。次世代版は `file_mode`（既定値 `0644`）、ディレクトリは `dir_mode`（既定値
`0755`）で書き、umask には左右されません。ほかに設定するものはありません。

サービスを別のユーザーで動かす場合だけ、共有の `group`（キャッシュのディレクトリには setgid も付きます）と、必要なら
より厳しいモードを設定します。

```toml
group = "www-data"
file_mode = "0640"
dir_mode = "0750"
```

```sh
sudo -u deploy imagenext-watch check --web-user www-data
```

サービスのユーザーが `group` に属していないか、Web サーバーが次世代版を読めない設定なら、`check --web-user` はエラーに
なります。状態のディレクトリは常に所有者とグループだけ（`0660` / `2770`）です。これらの設定を変えたらサービスを
再起動してください。最初の棚卸しで、既存のファイルのモードとグループを直します。
[権限](../reference/configuration#権限) と [キャッシュの構成](../reference/cache-layout#権限) を参照してください。

## 棚卸し

棚卸しはルート全体の走査で、`imagenext-batch run` と同じです。足りないものや古いものを変換し、消えたオリジナルの
次世代版を削除します。`imagenext-watch` は起動した直後に1回行い、その後は `inventory` の予定で行います。

| `inventory` | |
|---|---|
| `"0 3 * * *"`（既定値。FreeBSD では `"1h"`） | 5項目（分・時・日・月・曜日）の cron 式。サーバーのローカル時刻で解釈する |
| `"@hourly"`・`"@daily"` | 1時間ごと、毎日 0 時 |
| `"4h"` | 前回の棚卸しから数えた間隔（[時間の書き方](../reference/configuration#時間の書き方)） |

cron に足すものはありません。通知が出ない変更もあるので、棚卸しは止めないでください。

- **ネットワークファイルシステム**（NFS・SMB）や一部のコンテナのマウントでは、ほかのマシンからの変更が通知されません。
  ルートがそこにあると、`imagenext-watch` は起動時に `watch.unsupported` を記録し、棚卸しだけで追いかけます。
- 一度に非常に多くのファイルが変わると、通知を取りこぼすことがあります。そのとき `imagenext-watch` は `watch.overflow` を
  記録し、すぐに棚卸しを行います。

棚卸しはオリジナルと次世代版の日時を比べ、変わったものだけを変換します。キャッシュがそろっていれば、再起動や更新の
あとの起動時の棚卸しは軽く済みます。

書き込みの途中で変換してしまっても問題はありません。書き終えた時点で日時が変わり、次世代版と一致しなくなるので、
もう一度変換します。`settle`（既定値 `"2s"`）で、こうした二重の変換はほとんど避けられます。

## 負荷

最初の棚卸しはサイト全体を変換するので、大きなサイトでは数時間かかることがあります。サイトの応答を保つには、

- 小さなサーバーでは `jobs = 1`（1枚ずつ変換）のままにする
- ユニットはサービスを `Nice=10` と `IOSchedulingClass=idle` で動かす。ユニットを自分で書くときも残す
- `inventory` を空いている時間帯にする（既定は 3:00）

[負荷を抑える](../operations/#負荷を抑える) を参照してください。

## OS ごとの変更の通知

| | 仕組み | |
|---|---|---|
| Linux | inotify | ディレクトリごとに1つの監視。システムの上限がある（[次の節](#linux-監視の上限)） |
| FreeBSD | kqueue | ディレクトリだけを監視する（[後述](#freebsd-directories-only)） |
| macOS（テスト用。フォアグラウンド） | FSEvents | ツリー全体を1つのストリームで受け取る。大きなツリーでも使える |
| Windows | ReadDirectoryChangesW | ツリー全体を1つのハンドルで受け取る |

## Linux: 監視の上限

inotify はディレクトリごとに1つの監視を使います。`check` は、ルートの下のディレクトリの数と上限
（`fs.inotify.max_user_watches`）を表示します。上限を超えたディレクトリは `watch.limit` を記録し、棚卸しだけで補います。
上限を上げるには、次のようにします。

```sh
echo 'fs.inotify.max_user_watches = 524288' | sudo tee /etc/sysctl.d/90-imagenext.conf
sudo sysctl --system
```

## FreeBSD はディレクトリだけを監視する {#freebsd-directories-only}

kqueue は監視するファイルごとにファイルディスクリプタを1つ開く必要があるため、`imagenext-watch` はディレクトリだけを
監視します。ファイルの追加・削除・名前の変更はすぐに検知しますが、同じ名前のまま**上書き**された画像は検知せず、次の棚卸しで
変換します。そのため FreeBSD では、`inventory` の既定を毎日ではなく `"1h"` にしています。画像を必ず新しいファイルに書いてから
名前を変えて置き換える運用（多くのアップロードやデプロイのツールがそうしています）なら、棚卸しの間隔を延ばしてかまいません。

## デプロイ

何もする必要はありません。デプロイは通知のまとまりとして届き、`imagenext-watch` はそれを1回の棚卸しとして処理します。
今すぐ全体を棚卸ししたいときは、サービスを再起動してください。

::: warning キャッシュを消すデプロイ
`rsync --delete`・`git clean -fdx`・ドキュメントルートを丸ごと置き換えるデプロイは、`<root>/imagenext` を削除します。
デプロイの対象から外す（`rsync --exclude=/imagenext/`、`.gitignore` と `git clean -e imagenext`）か、`cache_dir` を
ルートの外に移してください（[nginx](../guide/serve-nginx)・[Apache](../guide/serve-apache)・[IIS](../guide/serve-iis)）。
消えてしまった場合は、作り直すまでオリジナルを配信します。`imagenext-watch` は `cache_dir` が消えたことに気づき、
すぐに棚卸しを行います。
:::

同じサイトに `imagenext-batch` も導入していると、状態のディレクトリとそのロックを共有します。`imagenext-watch` が
動いている間、デプロイのスクリプトや cron の `run` はすぐに終了コード `3` で終わります。害はなく、そもそも不要です。
一括変換を動かしていた [systemd のタイマーや cron](../batch/schedule) は削除してください。

## ディスクの空き

`imagenext-watch` は画像を変換する前と、待機中は1分ごとに、`cache_dir` のあるファイルシステムの空きを確かめます。
`min_free`（既定値 `"1GB"`、[サイズの書き方](../reference/configuration#サイズの書き方)）を下回ると変換を止め、
`disk.low` を1回記録します。その間はオリジナルを配信します。空きが戻ると `disk.ok` を記録して再開します。`status` は
空き容量と、変換を止めているかどうかを表示します。

## ログと監視

`imagenext-watch` は stderr にログを出し、systemd はそれを journald に残します。FreeBSD では rc.d のスクリプトが
`/var/log/imagenext-watch.log` に書き、`newsyslog` がローテーションします（パッケージが入れる
`/usr/local/etc/newsyslog.conf.d/imagenext-watch.conf`）。Windows のサービスには stderr がないので、
`log` → `file` を設定してください（ファイルに残したいときはどこでも同じです）。すべてのイベントの `form` は `watch` です。
棚卸しは `run.start` / `run.summary` として、`trigger`（`start`・`schedule`・`overflow`・`burst`）付きで記録します。
イベントと形式は [ログ](../reference/logging) を参照してください。

```sh
journalctl -u imagenext-watch -f
imagenext-watch status            # 件数、削減量、空き容量
```

監視のために設定する機能はありません。サービスが落ちると systemd が再起動します（`Restart=on-failure`）。FreeBSD では `daemon(8)` が、Windows ではサービスの回復の設定が同じことをします。起動に失敗し続けているサービスは
`imagenext-watch status` に表示されます。ログでは
`convert.failed`・`disk.low`・`watch.limit`・`watch.overflow`・`state.mismatch` に注意してください。スクリプトで
確かめたいときは、`imagenext-watch status --json` が最後の棚卸しの日時、失敗、未変換の数、空き容量、変換を止めているか
どうかを返します。[ログと監視](../operations/#ログと監視) を参照してください。

キャッシュと状態のディレクトリはいつでも作り直せます。バックアップの対象から外してください。

## コンテナ

`imagenext-watch` は Web サーバーの隣のコンテナでも動かせます。

- ドキュメントルートをバインドマウントする。Linux ではバインドマウント越しでも inotify が働くが、macOS と Windows の
  Docker Desktop のファイル共有では働かない。その場合は棚卸しだけで変換する
- `cache_dir` を所有する UID で動かす
- 状態のディレクトリはボリュームに置き、コンテナを作り直しても記録と設定が残るようにする
- ホストの `fs.inotify.max_user_watches` を上げる（[監視の上限](#linux-監視の上限)）。コンテナはホストの上限を共有する

## 設定を変えたら

`imagenext-watch` は起動したときに `watch.toml` を読みます。ファイルを編集したら再起動してください。

```sh
sudo systemctl restart imagenext-watch       # FreeBSD: service imagenext_watch restart
```

[変換の設定](../reference/configuration#リセットが必要な設定) を変えた場合は、起動時に `config.stale` を記録し、
キャッシュを作り直し（古い設定で作った次世代版を削除し）、最初の棚卸しですべてを変換し直します。その間はオリジナルを
配信します。`policy`・`extensions`・`cache_dir` を変えたら、Web サーバーの規則も出力し直してください。

## 更新

```sh
sudo apt update && sudo apt upgrade     # または dnf upgrade
sudo systemctl restart imagenext-watch
```

```sh
pkg upgrade && service imagenext_watch restart     # FreeBSD
```

既存の次世代版はそのまま使えます。キャッシュの構成を変えるリリースは、リリースノートにそう書きます。
[更新とリセット](../operations/upgrades) を参照してください。

## 削除

次の順に外します。Web サーバーの規則（外したら Web サーバーを再読み込み）、サービス
（`systemctl disable --now imagenext-watch`。FreeBSD では `service imagenext_watch stop` と
`sysrc -x imagenext_watch_enable`。そのあとパッケージを削除するか、アーカイブや Windows では
`imagenext-watch service uninstall` を実行）、最後に `cache_dir` と
状態のディレクトリです。[削除](../guide/install#削除) を参照してください。

## トラブルシューティング

| 症状 | 原因 |
|---|---|
| 起動時に終了コード `2` | `watch.toml` が不正（どのキーかは `imagenext-watch check` が示す）、ファイルがない、または `state.mismatch`：状態のディレクトリが別の `cache_dir` のもの。このサイトのほかのパッケージと `cache_dir`（または `state_dir`）を揃える |
| 起動時に終了コード `3` | 別の `imagenext-watch` か、`imagenext-batch` の `run` がこのサイトのロックを持っている |
| 差し替えたのに古い画像が出る | サービスが動いていない（`systemctl status imagenext-watch`）、またはルートが NFS・SMB にある（`watch.unsupported`）。変換は棚卸しだけで行われる |
| ログに `watch.limit` が出る | Linux の監視の上限が足りない。[監視の上限](#linux-監視の上限) を参照 |
| `Access denied` / `fs.error` | サービスのユーザーが `cache_dir` か状態のディレクトリに書き込めない。RHEL で `cache_dir` や `state_dir` を移した場合は SELinux のラベルを付ける（[SELinux がアクセスを拒否する](../operations/troubleshooting#selinux-denies-access)） |
| Web サーバーが次世代版に `403` を返す | `group` / `file_mode` では読めない。`imagenext-watch check --web-user www-data` で確かめる（[権限](#権限)） |
| ログに `disk.low` が出る | 空きが `min_free` より少ない。空きができるまでオリジナルを配信する（[ディスクの空き](#ディスクの空き)） |
| デプロイのあとオリジナルばかり返る | デプロイが `<root>/imagenext` を削除した（[デプロイ](#デプロイ)） |
| いつもオリジナルが返る | Web サーバーの規則がないか古い。[nginx](../guide/serve-nginx)・[Apache](../guide/serve-apache)・[IIS](../guide/serve-iis) を参照 |

ほかは共通の [トラブルシューティング](../operations/troubleshooting) を参照してください。
