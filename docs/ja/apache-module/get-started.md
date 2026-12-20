---
title: "はじめかた"
description: "mod_imagenext を導入し、バーチャルホストで有効にして確かめる手順です。"
---

# はじめかた

## 1. 導入

先に pkg.imagenext.net のリポジトリを登録してください（[インストール](../guide/install)）。パッケージは変換プログラムを同梱しており、
ほかに必要なものはありません。

```sh
# RHEL 互換
sudo dnf install mod_imagenext
# Debian / Ubuntu
sudo apt install libapache2-mod-imagenext
# FreeBSD（ports の apache24 用）
pkg install ap24-mod_imagenext
```

パッケージは `/var/lib/imagenext`（FreeBSD では `/var/db/imagenext`。[OS ごとの場所](../reference/configuration#per-operating-system)）を
作ります。モジュールと変換プログラムは Apache のユーザー（`apache`。Debian / Ubuntu では `www-data`、FreeBSD では `www`）で動きます。サイトごとのディレクトリは、起動時にマスタープロセスが root の権限で作ってそのユーザーに渡します。

モジュールの読み込みもパッケージが設定するので、バーチャルホストに設定を書くだけです。

| システム | `LoadModule` の行 | モジュール | 変換プログラム |
|---|---|---|---|
| Debian / Ubuntu | `/etc/apache2/mods-available/imagenext.load`（パッケージが `a2enmod imagenext` で有効にする） | `/usr/lib/apache2/modules/mod_imagenext.so` | `/usr/libexec/imagenext/apache/imagenext-convert` |
| RHEL 互換 | `/etc/httpd/conf.modules.d/10-imagenext.conf` | `/usr/lib64/httpd/modules/mod_imagenext.so` | `/usr/libexec/imagenext/apache/imagenext-convert` |
| FreeBSD | `/usr/local/etc/apache24/modules.d/280_mod_imagenext.conf`（`.sample` から作る。ports のサードパーティのモジュールの慣例） | `/usr/local/libexec/apache24/mod_imagenext.so` | `/usr/local/libexec/imagenext/apache/imagenext-convert` |

## 2. バーチャルホストで有効にする

`ImageNext On` で有効にします。既定は Off なので、モジュールを読み込むだけでは何もしません。

```apache
<VirtualHost *:443>
    ServerName   example.com
    DocumentRoot /var/www/html

    ImageNext On
    # 任意: そのほかの設定は ImageNext + CamelCase で書く
    # ImageNextPolicy     smallest
    # ImageNextShortCache 5s
    # ImageNextLongCache  1d
</VirtualHost>
```

ほかのファイルは要りません。オリジナルは `DocumentRoot` にあるものです。次世代版は
`/var/lib/imagenext/var-www-html/cache` に、記録などの状態は `/var/lib/imagenext/var-www-html/state` に置かれ、
どちらもドキュメントルートの外です。

```sh
sudo apachectl configtest && sudo systemctl reload apache2   # Debian, Ubuntu
sudo apachectl configtest && sudo systemctl reload httpd     # RHEL-compatible
# FreeBSD（apache24_enable=YES が必要: sysrc apache24_enable=YES）
apachectl configtest && service apache24 graceful
```

知らないディレクティブや誤った値は `configtest` が報告します。

## 3. 確認

```sh
curl -sI -H 'Accept: image/webp' https://example.com/img/photo.jpg | grep -i -E 'content-type|vary'
```

FreeBSD の基本システムには `curl` がありません。先に `pkg install curl` を実行してください（`fetch` は `Accept` ヘッダーを送れません）。

最初のリクエストはオリジナルを返し、応答のあとに変換します。少しあとのリクエストは WebP を返します。
画像の多いページは、何回か表示してから揃います。モジュールが同時に動かす変換プログラムは `jobs` 個（既定は 1）までで、
空きがなければ起動しないため、1回の表示で一部の画像を変換し、残りは次の表示以降で変換します。アクセスの前に既存の画像を
変換しておくには、[imagenext-batch](../batch/) を追加してください
（[imagenext-batch と組み合わせる](./operations#imagenext-batch-と組み合わせる)）。

次は [設定](./configuration) です。
