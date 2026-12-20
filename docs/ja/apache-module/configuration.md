---
title: "設定"
description: "mod_imagenext のディレクティブと書ける場所、モジュールが扱うリクエストです。"
---

# 設定

Apache モジュールは、サーバーの設定、バーチャルホスト、`.htaccess` に書くディレクティブで設定します。別の設定ファイルは
ありません。すべて Apache 自身の設定に書きます。

## ディレクティブ

| ディレクティブ | 書ける場所 | |
|---|---|---|
| `ImageNext On\|Off` | サーバー、バーチャルホスト、ディレクトリ、`.htaccess` | これらのパスでモジュールを有効・無効にします。既定は **Off** で、`LoadModule` だけでは何もしません。 |
| `ImageNextDebugHeader On\|Off` | サーバー、バーチャルホスト、ドキュメントルートの `.htaccess` | 判断の結果を `X-Imagenext` で返します。既定は Off。 |
| `ImageNextRoot <dir>` | サーバー、バーチャルホスト | オリジナルの場所。既定はバーチャルホストの `DocumentRoot`。 |
| `ImageNextCacheDir <dir>` | サーバー、バーチャルホスト | 次世代版と印の場所。既定は `/var/lib/imagenext/<site>/cache`。 |
| `ImageNextStateDir <dir>` | サーバー、バーチャルホスト | 状態のディレクトリ（`state_dir`）。記録、ロック、変換プログラムが読む `effective.toml` の場所。既定は `/var/lib/imagenext/<site>/state`。 |
| `ImageNextGroup`・`ImageNextFileMode`・`ImageNextDirMode` | サーバー、バーチャルホスト | 変換プログラムが書くもののグループとモード（[権限](../reference/configuration#権限)）。既定は、グループは親ディレクトリから引き継ぎ（通常は Apache のユーザーのグループ）、モードは `0644`、`0755`。 |
| `ImageNextJobs`・`ImageNextAvifThreads`・`ImageNextMaxPixels`・`ImageNextMaxFrames`・`ImageNextMaxSize`・`ImageNextMinFree`・`ImageNextRecords…`・`ImageNextCompareInode`・`ImageNextLog…` | サーバー、バーチャルホスト | マシンの資源（スレッド・メモリ・ディスク）、記録、ログの設定。 |
| `ImageNext<設定名> <値>` | サーバー、バーチャルホスト、ドキュメントルートの `.htaccess` | そのほかのすべての設定。 |

共通の設定はどれも、`ImageNext` のあとに設定名の単語を CamelCase でつなげたディレクティブで書きます。
`policy` → `ImageNextPolicy`、`short_cache` → `ImageNextShortCache`、`webp` → `quality` → `ImageNextWebpQuality`、
`records_max_readers` → `ImageNextRecordsMaxReaders` です。ディレクティブ名は大文字と小文字を区別しません。リストは空白で
区切ります。各設定の値と既定値は [設定](../reference/configuration) を参照してください。

```apache
<VirtualHost *:443>
    ServerName   example.com
    DocumentRoot /var/www/html

    ImageNext            On
    ImageNextPolicy      smallest
    ImageNextExclude     private/** tmp/**
    ImageNextShortCache  5s
    ImageNextLongCache   1d
    ImageNextWebpQuality 80

    <Directory "/var/www/html/downloads">
        ImageNext Off
    </Directory>
</VirtualHost>
```

- **変換の設定はサイト全体に効きます。** サーバーの設定、バーチャルホスト、ドキュメントルートの `.htaccess` のいずれかに
  書いてください。ディレクトリや、より深い場所の `.htaccess` で書けるのは `ImageNext On|Off` だけです。
- `.htaccess` に書くには、そのディレクトリに `AllowOverride FileInfo`（または `All`）が必要です（`mod_rewrite` と同じ）。
- **パスのディレクティブ**（`ImageNextRoot`・`ImageNextCacheDir`・`ImageNextStateDir`）と権限のディレクティブ
  （`ImageNextGroup`・`ImageNextFileMode`・`ImageNextDirMode`）は、サーバーの設定とバーチャルホストにだけ書けます。`.htaccess` には書けません。
  資源のディレクティブ（`ImageNextJobs`・`ImageNextAvifThreads`・`ImageNextMaxPixels`・`ImageNextMaxFrames`・`ImageNextMaxSize`・
  `ImageNextMinFree`）、記録（`ImageNextRecords`・`ImageNextRecordsMapSizeMb`・`ImageNextRecordsMaxReaders`・
  `ImageNextCompareInode`）、ログ（`ImageNextLog…`）も同じです。`.htaccess` を編集できる人が決めるのはサイトの画像の変換の
  しかたで、変換がサーバーの資源をどれだけ使うかではありません。
- `<site>` はルートのパスの `/` を `-` に置き換えたもの（`/var/www/html` → `var-www-html`）で、バーチャルホストごとに別の
  ディレクトリになります。パッケージが `/var/lib/imagenext` を作り、サイトのディレクトリは起動時にマスタープロセスが
  root の権限で作って Apache のユーザーに渡します。[形態ごとの既定値](../reference/configuration#形態ごとの既定値) を参照してください（表は Linux のパスです。FreeBSD では
  `/var/db/imagenext`。[OS ごとの場所](../reference/configuration#per-operating-system)）。
- 状態のディレクトリはモジュールではなくサイトのものです。同じサイトの image/next のパッケージはすべて同じ状態の
  ディレクトリを使うので、並べて使う `imagenext-batch` も同じロックと記録のもとで動きます。状態のディレクトリには、
  それが属するキャッシュのディレクトリ（`cache_dir`）が記録されています。別のキャッシュのディレクトリに結び付いた
  状態のディレクトリは使わず（エラーログに `state.mismatch`）、どの設定を揃えればよいかを示します。
- 知らないディレクティブや誤った値はエラーです。サーバーの設定とバーチャルホストの誤りは `apachectl configtest` が報告
  します。`configtest` は `.htaccess` を読まないため、そこでの誤りはほかのディレクティブと同じく `500` とエラーログに
  現れます。

モジュールは設定を共通のコアに渡し、コアが起動時と再読み込みのたび、および設定が変わったときは変換プログラムを起動する前に `<state_dir>/effective.toml` に書き出します。同梱の
変換プログラム（`/usr/libexec/imagenext/apache/imagenext-convert`）はこのファイルを読みます。
[imagenext-batch](./operations#imagenext-batch-と組み合わせる) も同じファイルを読めます。
[設定が変換プログラムに届くまで](../reference/configuration#設定が変換プログラムに届くまで) を参照してください。

## 扱うリクエスト

モジュールが扱うのは画像のリクエストだけです。次のすべてを満たすリクエストを扱います。

- パスが `extensions` のいずれかで終わる（既定は `jpg`・`jpeg`・`png`・`gif`。大文字と小文字を区別せず、クエリ文字列は
  無視します）
- メソッドが `GET` または `HEAD`
- Apache が静的ファイルとして配信する（PHP、プロキシ（`mod_proxy`）、FastCGI、CGI に渡さない）

mod_actions の Content-Type に対する `Action`（`Action image/jpeg /cgi-bin/watermark.cgi`）はハンドラーとして
見えません。モジュールが次世代版を返し、アクションは動きません。そうしたアクションを使う場所ではモジュールを止めるか
（その `<Directory>` / `<Location>` に `ImageNext Off`）、そのパスを `exclude` に入れてください。

それ以外のリクエストは、拡張子を1回比べるだけで素通りします。`stat` もヘッダーの追加もしません。扱うリクエストでも、
判断はファイルの `stat` と、記録を使う場合はその読み取り1回だけなので、目に見える遅れは生じません。

## 記録と Apache のプロセス

`records_max_readers`（`ImageNextRecordsMaxReaders`、既定は `1022`）は、同時に読み取る Apache のプロセスの数以上にしてください。
足りない分のプロセスはファイルだけで判断します（結果は正しいものの、遅くなります）。[記録](../reference/configuration#記録)
を参照してください。

## アクセスログに判断を残す

`%{IMAGENEXT}e` に `variant-webp`・`variant-avif`・`original`・`original-converting`・`pass` が入ります。

```apache
LogFormat "%h \"%r\" %>s %b imagenext=%{IMAGENEXT}e" imagenext
```
