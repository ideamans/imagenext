---
title: "設定"
description: "ngx_imagenext の imagenext ブロックと書ける場所、モジュールが扱うリクエストです。"
---

# 設定

nginx モジュールは、`server` に書く `imagenext { }` ブロックで設定します。別の設定ファイルはありません。すべて nginx
自身の設定に書きます。

## imagenext ブロック

```nginx
server {
    listen 443 ssl;
    server_name example.com;
    root /var/www/html;

    imagenext {
        policy      smallest;
        exclude     private/** tmp/**;
        short_cache 5s;
        long_cache  1d;
        webp {
            quality 80;
        }
    }

    location /downloads/ {
        imagenext off;
    }
}
```

- 空のブロック `imagenext { }` だけで、そのサーバーですべて既定値のまま有効になります。
- ブロックの中では、設定名を接頭辞なしで1行に1つ書き、`;` で終えます。グループは入れ子のブロック（`webp { }`・`avif { }`・
  `log { }`）で書きます。リストは空白で区切ります。各設定の値と既定値は [設定](../reference/configuration) を参照してください。
- `debug_header on;` で、判断の結果を `X-Imagenext` で返します。
- 知らない設定や誤った値はエラーです。`nginx -t` が報告します。

| ディレクティブ | 書ける場所 | |
|---|---|---|
| `imagenext { … }` | `server` | このサーバーでモジュールを有効にし、設定を書きます。 |
| `imagenext off;` | `location` | この location で無効にします。 |

どちらも `http` などほかの場所には書けません。

## パス

| キー | 既定値 |
|---|---|
| `root` | `server` の `root` |
| `cache_dir` | `/var/lib/imagenext/<site>/cache` |
| `state_dir` | `/var/lib/imagenext/<site>/state` |

`group`・`file_mode`・`dir_mode` で、変換プログラムが書くもののグループとモードを決めます（既定は、グループは親ディレクトリから引き継ぎ（通常は nginx のユーザーの
グループ）、モードは `0644`、`0755`。[権限](../reference/configuration#権限)）。

- サーバー自体に `root` がない場合（location の中にだけ `root` がある場合）は、ブロックに `root` を書く必要があります。
  `nginx -t` がそう報告します。
- `<site>` はルートのパスの `/` を `-` に置き換えたもの（`/var/www/html` → `var-www-html`）で、サーバーごとに別の
  ディレクトリになります。パッケージが `/var/lib/imagenext` を作り、サイトのディレクトリは起動時にマスタープロセスが
  root の権限で作って nginx のユーザーに渡します。[形態ごとの既定値](../reference/configuration#形態ごとの既定値) を参照してください（表は Linux のパスです。FreeBSD では
  `/var/db/imagenext`。[OS ごとの場所](../reference/configuration#per-operating-system)）。
- 状態のディレクトリはモジュールではなくサイトのものです。同じサイトの image/next のパッケージはすべて同じ状態の
  ディレクトリを使うので、並べて使う `imagenext-batch` も同じロックと記録のもとで動きます。状態のディレクトリには、
  それが属するキャッシュのディレクトリ（`cache_dir`）が記録されています。別のキャッシュのディレクトリに結び付いた
  状態のディレクトリは使わず（エラーログに `state.mismatch`）、どの設定を揃えればよいかを示します。

モジュールは設定を共通のコアに渡し、コアが起動時と再読み込みのたび、および設定が変わったときは変換プログラムを起動する前に状態のディレクトリ（`state_dir`）の `effective.toml`
に書き出します。同梱の変換プログラム（`/usr/libexec/imagenext/nginx/imagenext-convert`）はこのファイルを読みます。
[imagenext-batch](./operations#imagenext-batch-と組み合わせる) も同じファイルを読めます
（`imagenext-batch run --config …/state/effective.toml`）。
[設定が変換プログラムに届くまで](../reference/configuration#設定が変換プログラムに届くまで) を参照してください。

## 扱うリクエスト

モジュールが扱うのは画像のリクエストだけです。次のすべてを満たすリクエストを扱います。

- パスが `extensions` のいずれかで終わる（既定は `jpg`・`jpeg`・`png`・`gif`。大文字と小文字を区別せず、クエリ文字列は
  無視します）
- メソッドが `GET` または `HEAD`
- nginx が静的ファイルとして配信する（その location に `proxy_pass`・`fastcgi_pass` などのハンドラーがない）

モジュールはシンボリックリンクをたどり、`disable_symlinks` を適用しません。nginx が拒否する（`403`）リンク経由の画像も
変換し、次のリクエストからは次世代版を返します。変換するのは、ルートの中を指すリンクだけです。`disable_symlinks`
が重要な場所（共用サーバーの `if_not_owner`）では、そのパスを `exclude` に入れるか、そこでモジュールを止めてください
（その `location` に `imagenext off;`）。

それ以外のリクエストは、拡張子を1回比べるだけで素通りします。`stat` もヘッダーの追加もしません。扱うリクエストでも、
判断はファイルの `stat` と、記録を使う場合はその読み取り1回だけなので、目に見える遅れは生じません。

## 記録と nginx のワーカー

`records_max_readers`（既定は `1022`）は、同時に読み取る nginx のプロセスの数以上にしてください。足りない分のプロセスは
ファイルだけで判断します（結果は正しいものの、遅くなります）。[記録](../reference/configuration#記録) を参照してください。

## アクセスログに判断を残す

`$imagenext` に `variant-webp`・`variant-avif`・`original`・`original-converting`・`pass` が入ります。

```nginx
log_format imagenext '$remote_addr "$request" $status $body_bytes_sent imagenext=$imagenext';
```

動的モジュールは、nginx のビルドと完全に一致している必要があります。nginx.org の stable と mainline の
リポジトリ向けと、対応する各ディストリビューションの nginx 向けにパッケージを用意します。
