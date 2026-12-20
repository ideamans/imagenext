---
title: "はじめかた"
description: "ngx_imagenext を導入し、サーバーで有効にして確かめる手順です。"
---

# はじめかた

## 1. 導入

先に pkg.imagenext.net のリポジトリを登録してください（[インストール](../guide/install)）。パッケージは変換プログラムを同梱しており、
ほかに必要なものはありません。ディストリの nginx の版に合わせて作っているので、nginx を更新するときはモジュールも
一緒に更新してください（どちらもリポジトリから入れていれば、`apt upgrade`・`dnf upgrade` で揃います）。

```sh
# RHEL 互換
sudo dnf install nginx-module-imagenext
# Debian / Ubuntu
sudo apt install libnginx-mod-http-imagenext
```

FreeBSD では、モジュールは pkg リポジトリの nginx の版ごとに作ったアーカイブ
`nginx-module-imagenext_<version>_freebsd_amd64_nginx-<nginx の版>.tar.gz` です（`https://pkg.imagenext.net/download/nginx-module-imagenext/`。
[アーカイブ](../guide/install#アーカイブ)）。作った版の nginx にしか読み込めないので、`nginx -v` に合うものを取得してください。
お使いの nginx の版のものがまだなければ、[Apache モジュール](../apache-module/)・[imagenext-watch](../watch/)・
[Web サーバー](../server/) を使ってください。root で次のとおり導入します。

```sh
tar xzf nginx-module-imagenext_*_nginx-1.30.9.tar.gz && cd nginx-module-imagenext_*/
install -m 0755 ngx_http_imagenext_module.so /usr/local/libexec/nginx/
install -d -m 0755 /usr/local/libexec/imagenext/nginx /var/db/imagenext
install -m 0755 imagenext-convert /usr/local/libexec/imagenext/nginx/
```

さらに `/usr/local/etc/nginx/nginx.conf` の先頭（どのブロックにも入れない位置）に
`load_module /usr/local/libexec/nginx/ngx_http_imagenext_module.so;` を加えます（FreeBSD だけです。Linux のパッケージは
モジュールを自分で読み込みます）。`pkg upgrade` で nginx の版が変わると、nginx は古いモジュールを読み込みません。先に新しい版の
アーカイブを取得するか、更新の前に `load_module` の行と `imagenext { }` ブロックを外してください。同じ手順はアーカイブの
`INSTALL.txt` にもあります。

パッケージは `/var/lib/imagenext`（FreeBSD では `/var/db/imagenext`。[OS ごとの場所](../reference/configuration#per-operating-system)）を
作ります。モジュールと変換プログラムは nginx のユーザー（`nginx`。Debian / Ubuntu では
`www-data`）で動きます。サイトごとのディレクトリは、起動時にマスタープロセスが root の権限で作ってそのユーザーに渡します。

## 2. サーバーで有効にする

Linux では、モジュールはパッケージが読み込みます（Debian / Ubuntu: `/etc/nginx/modules-enabled/50-mod-http-imagenext.conf`、
RHEL 互換: `/usr/share/nginx/modules/mod-http-imagenext.conf`）。`load_module` の行は書き足さないでください。二重に読み込むと
`nginx -t` が `module "ngx_http_imagenext_module" is already loaded` で失敗します。`server` に `imagenext { }` ブロックを
足します。空のブロックだけで、すべて既定値のまま有効になります。

```nginx
http {
    server {
        server_name example.com;
        root /var/www/html;

        imagenext {
            # 任意: そのほかの設定
            # policy      smallest;
            # short_cache 5s;
            # long_cache  1d;
        }
    }
}
```

**`root` は上のように `server { }` に書きます。** モジュールは `server` ブロックの `root` を読みます。FreeBSD の既定の
`nginx.conf` は `location / { }` の中にしか書いていないので、その行を `server { }` へ移してください。移さないと `nginx -t` が
`imagenext: no root` で止まります。

ほかのファイルは要りません。オリジナルはサーバーの `root` にあるものです。次世代版は
`/var/lib/imagenext/var-www-html/cache` に、記録などの状態は `/var/lib/imagenext/var-www-html/state` に置かれ、
どちらもドキュメントルートの外です。

```sh
sudo nginx -t && sudo systemctl reload nginx
```

知らない設定や誤った値は `nginx -t` が報告します。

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
