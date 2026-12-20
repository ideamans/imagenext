---
title: "はじめかた"
description: "ローカルのドキュメントルート向けに imagenext-server を導入し、nginx や Apache の裏に置いて確かめる手順です。"
---

# はじめかた

## 1. 導入

```sh
sudo apt install imagenext-server    # または sudo dnf install imagenext-server
```

先に pkg.imagenext.net のリポジトリを登録してください（[インストール](../guide/install)）。パッケージは
`imagenext-server` のサービスを無効の状態で導入しますが、サービスは起動しません。サービスは Web サーバーのユーザー
（`www-data`。RHEL 互換では `apache`。[変換するユーザー](../reference/configuration#service-user)）で動きます。FreeBSD の
パッケージ（`pkg install imagenext-server`）も同じように rc.d のスクリプトを導入します（[FreeBSD](./operations#freebsd)）。
Windows のインストールスクリプト（`install.ps1`。[インストール](../guide/install#windows)）はプログラムだけを導入するので、アーカイブの場合と同じく、
`imagenext-server service install` で [サービスとして登録](./operations#サービスとして登録する) してください。
テスト用の macOS（`brew install imagenext/tap/imagenext-server`）では、フォアグラウンドで実行します。

## 2. 設定

パッケージの `/etc/imagenext/server.toml`（FreeBSD では `server.toml.sample` をコピー）には、すでに次の値が入っています。
異なる場合だけ書き換えてください。

```toml
root = "/var/www/html"
listen = "127.0.0.1:8090"
```

次世代版と状態は、既定で `/var/lib/imagenext/var-www-html/{cache,state}` に置きます。パッケージは
`/var/lib/imagenext` を作り、サイトのディレクトリは常駐プログラムを起動する前に unit が root の権限で作って
Web サーバーのユーザーに渡します。このユーザーはもともと `root` を読めます
（[ディレクトリ](./configuration#ディレクトリ)）。

**RHEL 互換の OS で nginx だけが配信するサイト**には `apache` ユーザーがありません。サービスを `nginx` で動かしてください
（ユニットのユーザーが存在しなければ `check` が警告します）。

```sh
sudo systemctl edit imagenext-server     # 下の3行を加えて保存する
```

```ini
[Service]
User=nginx
Group=nginx
```

```sh
sudo -u www-data imagenext-server check     # RHEL: -u apache（または nginx）
sudo systemctl enable --now imagenext-server
```

## 3. Web サーバーの裏に置く

`imagenext-server` へ渡すのは画像のリクエストだけで、しかも **Web サーバー自身のアクセス制御を通った後**にします。
サーバーは `root` の下のどのファイルも読むので、Web サーバーで保護したディレクトリ（`Require all denied`、Basic 認証、
IP アドレスの許可リスト）へのリクエストは、渡す前に拒否されなければなりません。

nginx。`imagenext-server` が止まっている間はオリジナルを配信するよう、代わりの経路を加えます（ないとすべての画像が
`502` になります）。`server` ブロックの中、`root` の隣に書きます。

```nginx
location ~* \.(?:jpe?g|png|gif)$ {
    proxy_pass http://127.0.0.1:8090;
    proxy_set_header Accept $http_accept;
    proxy_intercept_errors on;
    error_page 502 504 = @imagenext_original;
}

location @imagenext_original {
    try_files $uri =404;
}
```

- **`root` は `server { }` に書きます。** 代わりの経路は `root` を `server` ブロックから受け継ぎます。FreeBSD の既定の
  `nginx.conf` のように `location / { }` の中にしか `root` がないと、代わりの経路は nginx の組み込みのルートを使い、
  サーバーが止まっている間は `404` を返します。`root` の行を `server { }` へ移してください。
- **保護したディレクトリには `^~` が要ります。** nginx は普通の前方一致の location よりこの正規表現の location を優先する
  ので、`location /members/ { deny all; }` は画像に効かなくなります。`location ^~ /members/ { … }` と書いてください
  （[保護されたディレクトリ](../guide/serve-nginx#保護されたディレクトリ)）。

Apache（`mod_rewrite` と `mod_proxy_http`。Apache にはこの代わりの経路がないので、imagenext-server を動かし続けて
ください）。ドキュメントルートのディレクトリに書き、`<Directory>` ブロックと `.htaccess` を先に確かめさせます。

```apache
<Directory "/var/www/html">
    RewriteEngine On
    RewriteRule "\.(?i:jpe?g|png|gif)$" "http://127.0.0.1:8090%{REQUEST_URI}" [P]
</Directory>
```

::: code-group

```sh [Debian / Ubuntu]
sudo a2enmod rewrite proxy_http
# 上のブロックを /etc/apache2/conf-available/imagenext-server.conf に書いてから:
sudo a2enconf imagenext-server
sudo apachectl configtest && sudo systemctl restart apache2
```

```sh [RHEL 互換]
# mod_rewrite と mod_proxy_http は最初から読み込まれています。
# 上のブロックを /etc/httpd/conf.d/imagenext-server.conf に書いてから:
sudo apachectl configtest && sudo systemctl restart httpd
```

```sh [FreeBSD]
# /usr/local/etc/apache24/httpd.conf で rewrite_module・proxy_module・proxy_http_module の
# LoadModule の行のコメントを外し、上のブロック（パスは "/usr/local/www/apache24/data"）を
# /usr/local/etc/apache24/Includes/imagenext-server.conf に書いてから:
apachectl configtest && service apache24 restart
```

:::

::: warning ProxyPass は使わない
`ProxyPass`（`<Location>` や `<LocationMatch>` の中でも）は、Apache がリクエストをファイルに対応づける前に渡してしまうので、
`<Directory>` ブロックも `.htaccess` も効きません。保護したディレクトリの画像が誰にでも配信されます。`<Directory>` の中の
`RewriteRule … [P]` は、それらを確かめた後に動きます。
:::

自分の `.htaccess` に書き換えの規則（WordPress が書くような `RewriteEngine On`）を持つディレクトリでは、その規則がこの
規則に置き換わり、Apache が画像をオリジナルのまま自分で配信します。アプリケーションの規則がそこでは優先されます。
ドキュメントルートの `.htaccess` に書き換えの規則がある場合は、2行（`RewriteEngine On` と `RewriteRule`）をその `.htaccess`
の先頭に書いてください（`AllowOverride FileInfo`）。

**SELinux（RHEL 互換）。** パッケージのポリシーにより、Web サーバーは既定のポート 8090 に接続できます。`listen` を別の
ポートにした場合は、そのポートに同じラベルを付けてください。付けないとすべての画像が `502` になります（エラーログに
`connect() … (13: Permission denied)`）。`http_port_t` では解決しません（Web サーバーは既定でそこへ接続できません）。

```sh
sudo dnf install policycoreutils-python-utils     # semanage。最小構成にはありません
sudo semanage port -a -t imagenext_port_t -p tcp 8091
```

## 4. 確認

```sh
curl -sI -H 'Accept: image/webp' https://example.com/img/photo.jpg | grep -i -E 'content-type|vary'
```

FreeBSD の基本システムには `curl` がありません。先に `pkg install curl` を実行してください（`fetch` は `Accept` ヘッダーを送れません）。

最初のリクエストはオリジナルを返し、応答のあとに変換します。少しあとのリクエストは WebP を返します。

## 5. 必要なら、アクセスの前に変換しておく

```sh
sudo -u www-data imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

`imagenext-batch` は別のパッケージです。Web サーバーが起動時に書き出す `effective.toml` には、Web サーバーの設定とディレクトリが
入っているので、バッチ処理も Web サーバーと同じように変換します。

変更できないオリジンに使う場合は [プロキシとして使う](./proxy) を参照してください。次は [設定](./configuration) です。
