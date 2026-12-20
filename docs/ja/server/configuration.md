---
title: "設定"
description: "imagenext-server の設定ファイル /etc/imagenext/server.toml（ローカルとプロキシの両モード）、既定のディレクトリ、リバースプロキシの設定です。"
---

# 設定

## 設定ファイル

`imagenext-server` は `/etc/imagenext/server.toml`（Windows では `%ProgramData%\imagenext\server.toml`）か、
`--config` で指定したファイルを読みます。キーは平らに並べ、テーブルにするのは `webp`・`avif`・`log` だけです。

```toml
root = "/var/www/html"
listen = "127.0.0.1:8090"
policy = "webp"
short_cache = "5s"
long_cache = "1d"

[webp]
quality = 80
```

知らないキーはエラーになり、`imagenext-server check` が報告します。ほかの形態のために書いたファイル（バッチ処理の
`batch.toml` など）は Web サーバーには使いません。ファイルではなく値を写してください。

## Web サーバーの設定

| キー | 既定値 | |
|---|---|---|
| `listen` | `"127.0.0.1:8090"` | `host:port` または `unix:/path` |
| `origin` | なし | 指定すると [プロキシのモード](./proxy) になる：`https://origin.example.com` |
| `origin_host` | オリジンのホスト名 | プロキシのモード：オリジンに送る `Host` ヘッダー |
| `origin_timeout` | `"10s"` | プロキシのモード：オリジンの応答をこの時間まで待つ |
| `error_cache` | `"10s"` | プロキシのモード：オリジンのエラーをこの期間覚えておき、過ぎたら問い合わせ直す |
| `revalidate` | `"1h"` | プロキシのモード：取得したオリジナルをこの期間は新しいものとして扱う。過ぎたら、次のリクエストで応答する前にオリジンに更新を確かめる |
| `debug_header` | `false` | 判断の結果を `X-Imagenext` で返す |

ほかの項目（`root`・`cache_dir`・`state_dir`・`policy`・`short_cache`・`long_cache`・`jobs`・`log` など）は
すべての形態に共通です。[設定](../reference/configuration) を参照してください。

## ディレクトリ

| キー | ローカルのモード | プロキシのモード |
|---|---|---|
| `root` | 必須（ドキュメントルート） | `/var/lib/imagenext/<site>/originals`（取得したオリジナルの置き場所） |
| `cache_dir` | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/cache` |
| `state_dir` | `/var/lib/imagenext/<site>/state` | `/var/lib/imagenext/<site>/state` |

`<site>` は、ローカルのモードではルートのパスの `/` を `-` に置き換えたもの（`/var/www/html` → `var-www-html`）、
プロキシのモードではオリジンのホスト名（`origin.example.com`）です。1台で複数のサイトを扱っても、ディレクトリが
重なることはありません。次世代版は常駐プログラム自身が返すので、書き込むものをドキュメントルートの中に置く必要は
ありません。パッケージは `/var/lib/imagenext`（root の所有）を作り、サイトのディレクトリは常駐プログラムを起動する前に
unit が root の権限で作って Web サーバーのユーザー（[変換するユーザー](../reference/configuration#service-user)）に渡します。Windows では `/var/lib/imagenext` は
`%ProgramData%\imagenext` です。[形態ごとの既定値](../reference/configuration#形態ごとの既定値) と
[キャッシュの構成](../reference/cache-layout) を参照してください。

状態のディレクトリは常駐プログラムではなくサイトのものです。同じサイトの image/next のパッケージはすべて同じ状態の
ディレクトリを使うので、並べて使う `imagenext-batch` も同じロックと記録のもとで動きます。状態のディレクトリには、
それが属するキャッシュのディレクトリ（`cache_dir`）が記録されています。別のキャッシュのディレクトリに結び付いた
状態のディレクトリは使わず（`state.mismatch`、終了コード 2）、どの設定を揃えればよいかを示します。

## UNIX ソケット

```toml
listen = "unix:/run/imagenext/imagenext.sock"
```

```nginx
proxy_pass http://unix:/run/imagenext/imagenext.sock;
```

Web サーバーのユーザーがソケットに書き込める必要があります（パッケージの systemd のユニットがグループを
設定します）。

## リバースプロキシ

- ブラウザの `Accept` ヘッダーを渡してください（nginx は既定で渡します。ヘッダーを書き換える場合も残して
  ください）。
- リバースプロキシでキャッシュする（`proxy_cache`）場合は、`Vary: Accept` に従う必要があります。nginx は従い
  ます。
- 常駐プログラムに回すのは画像のパスだけにし、それ以外は Web サーバーが扱います。

## 画像以外のパス

対象外のファイル（ほかの拡張子、除外したパス）へのリクエストを受け取った場合は、普通の静的ファイルとして返す
ので、ディレクトリごと回しても問題ありません。
