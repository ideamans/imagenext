---
title: "はじめかた"
description: "imagenext-watch を導入し、watch.toml を書き、Web サーバーの規則を組み込み、サービスを起動して、画像が変わるたびに変換を始めます。"
---

# はじめかた

## 1. 導入する

apt・dnf・FreeBSD の pkg では、[インストール](../guide/install) のとおりに pkg.imagenext.net のリポジトリを1回追加してから、次のようにします。

```sh
sudo apt install imagenext-watch    # Debian / Ubuntu
sudo dnf install imagenext-watch    # RHEL 互換
pkg install imagenext-watch         # FreeBSD
brew install imagenext/tap/imagenext-watch    # macOS
imagenext-watch version
```

```powershell
# Windows（管理者として）: %ProgramFiles%\imagenext に導入し、PATH に加えます
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-watch
```

（winget・Chocolatey・Scoop のパッケージは公開を予定しています。公開までは、インストールスクリプトを使ってください。）

Linux と FreeBSD のパッケージは、サービスも無効の状態で入れます。systemd のユニット `imagenext-watch.service`、または
rc.d のスクリプト `/usr/local/etc/rc.d/imagenext_watch` です（[FreeBSD のサービス](../reference/configuration#freebsd-services)）。
サービスは Web サーバーのユーザー（`www-data`。RHEL 互換では `apache`、FreeBSD では `www`。
[変換するユーザー](../reference/configuration#service-user)）で動きます。Windows のインストールスクリプトはプログラムだけを入れるので、
手順 3 でサービスを登録します。手元で試すための macOS にはサービスがなく、フォアグラウンドで実行します（手順 4）。

## 2. watch.toml を書く

`imagenext-watch` は必ず設定ファイルを読みます。`/etc/imagenext/watch.toml`（Windows では
`%ProgramData%\imagenext\watch.toml`。FreeBSD では `/usr/local/etc/imagenext/watch.toml.sample` を `watch.toml` にコピーして使う）か、`--config` で指定したファイルです。起動時に動くサービスの設定を、誰かのシェルの
履歴にしか残らないコマンドラインに頼らせないためです。

```toml
# /etc/imagenext/watch.toml
root = "/var/www/html"
cache_dir = "/var/www/html/imagenext"   # 既定値: <root>/imagenext
policy = "webp"

inventory = "0 3 * * *"   # 毎日 3:00（サーバーの時刻）に棚卸し。起動したときにも1回行う。FreeBSD では "1h"
settle = "2s"             # ファイルの変化がこの時間止まってから変換する
```

キャッシュはルートの中に置きます。そうすれば、どの Web サーバーも通常のファイルの扱いで次世代版を配信できます。記録とロックは
状態のディレクトリに置きます。既定は `/var/lib/imagenext/var-www-html/state` で、ドキュメントルートの外です。
`inventory` と `settle` は省略でき、上の値が既定値です（FreeBSD では `inventory` の既定は `"1h"` です。
[FreeBSD はディレクトリだけを監視する](./operations#freebsd-directories-only)を参照してください）。すべてのキーは [設定](../reference/configuration) を参照してください。

`inventory` には `@hourly`・`@daily` や、`"4h"` のような間隔（[時間の書き方](../reference/configuration#時間の書き方)）も
書けます。[棚卸し](./operations#棚卸し) を参照してください。

サービスは Web サーバーのユーザーで動くので、書き込んだ次世代版（umask にかかわらず `0644`、ディレクトリは `0755`）を
Web サーバーはそのまま読めます。`group` と `file_mode` が要るのは、ほかのユーザーが変換する場合だけです
（[権限](../reference/configuration#権限)）。

## 3. サービス

**Linux と FreeBSD のパッケージで入れたなら、ここで行うことはありません。** サービスは入っているので、手順 6 で有効に
します。サイトを既定とは別のユーザーが配信している場合（RHEL 互換の OS で nginx を使う場合など）は、ここで変更します
（[変換するユーザー](../reference/configuration#service-user)）。

**Windows とアーカイブでは**、`service install` で登録します。パッケージが入れるのと同じユニットや rc.d のスクリプト
（Windows では `LocalService` で動き、失敗すると再起動されるサービス）を書き込み、`cache_dir` と `/var/lib/imagenext` の下の
サイトのディレクトリを作ってサービスのユーザーに渡します（ほかの OS での場所は [OS ごとの場所](../reference/configuration#per-operating-system)）。まず行うことを
示して確認を取り、すべての手順を実行できるかを検査してから変更します。検査に失敗すれば何も変更しません
（[システムに変更を加えるコマンド](../reference/system-changes)）。サービスは起動しません。

```sh
sudo imagenext-watch service install
```

```powershell
imagenext-watch service install --config C:\ProgramData\imagenext\watch.toml
```

詳細とユニットの中身は [運用](./operations#サービス) を参照してください。

## 4. 確かめて、手元で動かしてみる

```sh
sudo -u www-data imagenext-watch check     # RHEL: -u apache（または nginx）。FreeBSD: su -m www -c 'imagenext-watch check'
```

`check` は `watch.toml`、権限、ルートのファイルシステムが変更を通知するかどうかを確かめます。Linux では、監視する
ディレクトリの数とシステムの上限も表示します（[監視の上限](./operations#linux-監視の上限)）。キャッシュと状態のディレクトリは
まだありません。`check` はこれらを「サービスの起動時に作られる」と表示します。ドキュメントルートはたいてい root の持ち物なので、
サービスは起動のたびに root でこれらを作り（`prepare`）、自分のユーザーに渡します。

それより前にフォアグラウンドで試すときは、先に同じ方法で作っておきます。

```sh
sudo imagenext-watch prepare               # Web サーバーのユーザーに渡す。ほかのユーザーは --user nginx。FreeBSD: root で実行
sudo -u www-data imagenext-watch
```

コマンドを付けないと、`imagenext-watch` はサービスと同じようにフォアグラウンドで動きます。ログは stderr に出ます。
`start`、最初の棚卸しのあと、変換した画像ごとに `convert.done` が1行出ます。ルートに画像をコピーして、変換されることを
確かめてください。Ctrl+C で止まります。macOS ではこの方法で実行します。

最初の棚卸しはサイト全体を変換するので、大きなサイトでは数時間かかることがあります。小さなサーバーでは `jobs = 1` のままに
してください。サービスは低い優先度（`Nice=10`、I/O は idle）で動きます。[負荷](./operations#負荷) を参照してください。

## 5. 配信する

Web サーバーの設定を出力し、1回組み込みます。

- [nginx](../guide/serve-nginx): `imagenext-watch gen nginx`
- [Apache（.htaccess）](../guide/serve-apache): `imagenext-watch gen htaccess`
- [IIS](../guide/serve-iis): `imagenext-watch gen iis`

## 6. サービスを起動する

```sh
sudo systemctl enable --now imagenext-watch
journalctl -u imagenext-watch -f
```

```sh
# FreeBSD
sysrc imagenext_watch_enable=YES
service imagenext_watch start
tail -f /var/log/imagenext-watch.log
```

```powershell
Start-Service imagenext-watch
```

これで、新しい画像や差し替えた画像は、書き込まれた数秒後に変換されます。デプロイのときに追加の作業は要りません。

::: warning キャッシュを消すデプロイ
`rsync --delete`・`git clean -fdx`・ドキュメントルートを丸ごと置き換えるデプロイは、`<root>/imagenext` を削除します。
デプロイの対象から外す（`--exclude=/imagenext/`、`git clean -e imagenext`）か、`cache_dir` をルートの外に移してください。
消えてしまった場合はオリジナルを配信し、`imagenext-watch` がすぐにすべてを変換し直します（[デプロイ](./operations#デプロイ)）。
:::

日々の運用は [運用](./operations) を参照してください。
