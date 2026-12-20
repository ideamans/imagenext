---
title: "設定"
description: "imagenext-php の設定を書く PHP の配列 imagenext/config.php、生成する .htaccess の規則、imagenext-php が自分のファイルを守る方法です。"
---

# 設定

## config.php

設定は `imagenext/config.php` に書きます。配列を返す PHP のファイルです。

```php
<?php
return [
    // imagenext-php だけの設定
    'admin_token_sha256' => 'b52a...04',   // imagenext-batch gen admin-token で生成
    'background'         => 'auto',
    'serve'              => 'php',

    // 共通の設定
    'policy'      => 'webp',
    'min_saving'  => 0.05,
    'exclude'     => ['private/**'],
    'short_cache' => '5s',
    'long_cache'  => '1d',
    'jobs'        => 1,
    'webp'        => ['quality' => 80],
    'avif'        => ['preset' => 'balanced', 'quality' => 60],
    'log'         => ['level' => 'info'],
];
```

バッチ処理や Web サーバーのような TOML のファイルではなく PHP にしている理由は次のとおりです。

- PHP はリクエストのたびに最初から実行されるので、`imagenext.php` に届くリクエスト（既定ではすべての画像の
  リクエスト）のたびに設定を読みます。
  `config.php` はただの `include` で済みます（オペコードキャッシュが有効ならそこに保持されます）。TOML の
  ファイルなら、そのたびに PHP のコードで解析することになります。
- ブラウザから直接開いても、`config.php` は何も出力しません。PHP が実行し、配列を返すだけだからです。
  `.htaccess` による保護が効いていなくても、管理用のトークンのハッシュは表示されません。
- 構文の誤りでサイトが壊れることはありません。`imagenext.php` が `ParseError` を捕まえ（`[,]` や関数の再定義など
  PHP が捕まえられないエラーもシャットダウン関数で受け止め）、オリジナルをそのまま返し、エラーをログ
  （`imagenext/.state/log/imagenext.log`）に書きます。

知らないキーもエラーになります。オリジナルを返してログに書き、`?setup` にも表示します。

## imagenext-php の設定

| キー | 既定値 | |
|---|---|---|
| `admin_token_sha256` | 必須 | `?setup` と `?status` に使うトークンのハッシュ。有効なハッシュがないと設定が不完全とみなされ、入れるまで画像はオリジナルのまま配信されます。管理画面を閉じたいときは、空にせず新しいハッシュに置き換えてトークンを捨ててください。 |
| `background` | `'auto'` | `auto` はホスティングが許せば応答のあとに変換を起動し、`off` は起動しません（cron か CGI を使う）。 |
| `serve` | `'php'` | `php` は画像のリクエストをすべて `imagenext.php` に通し、差し替えたオリジナルを次のリクエストで反映します。`direct` は既存の次世代版を Apache が直接返します（[後述](#serve)）。 |

ほかの項目はすべての形態に共通で、同じ名前と値を PHP の配列で書きます。[設定](../reference/configuration) を
参照してください。`root` は不要です。`imagenext/` の1つ上のディレクトリがルートになります。

## ディレクトリ

```text
/public_html/                     root（imagenext/ の1つ上のディレクトリ）
└── imagenext/
    ├── imagenext.php
    ├── config.php                設定
    ├── .htaccess                 imagenext.php と次世代版だけを許可する
    ├── bin/<プラットフォーム>/imagenext-batch   同梱の変換プログラム：linux-amd64、linux-arm64、freebsd-amd64
    ├── cache/                    cache_dir：次世代版
    └── .state/                   state_dir：記録、ロック、effective.toml、log/imagenext.log
```

キャッシュのディレクトリ（`cache_dir`）は、`'serve' => 'direct'` でも動くよう（そのとき Apache が PHP を通さずに
次世代版を配信します）、ドキュメントルートの中に置きます。状態のディレクトリ（`state_dir`）とあわせて場所は変えられますが、
`direct` では `cache_dir` をドキュメントルートの中に（`php` なら PHP が読める場所ならどこでも構いません）、`state_dir` は
ダウンロードできない場所に置いてください。[キャッシュの構成](../reference/cache-layout) を
参照してください。

ファイルは PHP のユーザーが `file_mode`（既定値 `0644`）、ディレクトリは `dir_mode`（既定値 `0755`）で書きます。
`group` で共有のグループを設定できます（[権限](../reference/configuration#権限)）。PHP と Apache が同じユーザーで動く
共用サーバーでは、既定値のままで構いません。

## 変換プログラムに設定が届くまで

`imagenext.php` は、同梱の `imagenext-batch` を起動する前に、`config.php` と食い違っていれば
`config.php` から `imagenext/.state/effective.toml` を書きます。変換プログラムはこのファイルを読むので、
編集するのは `config.php` だけです。cron や [CGI のスクリプト](../batch/cgi) も同じファイルを使います：
`imagenext/bin/linux-amd64/imagenext-batch run --config imagenext/.state/effective.toml`（ホスティングの
プラットフォームのバイナリ。設定のページが行を示します）。このファイルは `log` → `file` を指定するので、変換プログラムも
`imagenext/.state/log/imagenext.log` に記録します。`serve` も書くので、有効な配信の方式がわかります（変換プログラム自身は
使いません）。`admin_token_sha256` は書きません。このハッシュは管理画面のログインの署名に使うため、PHP が実行するだけで
中身を送らない `config.php` にだけ置きます。

## 設定を変えたら {#changing-settings}

`config.php` を編集してアップロードするだけです。ほかの操作は要りません。たいていの設定は次のリクエストから効きます。
変換の設定（`policy`・`min_saving`・`extensions`・`icc`、`threads` を除く `webp`・`avif`、上限）は次世代版の中身を
変えるため、キャッシュを作り直す必要があります（[リセットが必要な設定](../reference/configuration#リセットが必要な設定)）。
`imagenext.php` はほかの形態と同じく、これを自分で行います。

1. 次の画像のリクエストが、`effective.toml` が `.state/settings`（キャッシュを作ったときの設定）より新しいことに気づきます。
   増えるのは `stat` 1回で、設定を確かめたあとはリクエストごとに確かめることはありません。
2. 同梱の変換プログラムが確かめるまでと作り直している間は、古い次世代版を返しません。リクエストには短いキャッシュで
   オリジナルを返します。
3. その応答のあとで変換プログラムが設定を確かめます（`imagenext-batch status`）。変わったのがほかの設定（`short_cache`・
   `jobs`・`log` など）だけなら、すぐに次世代版の配信に戻ります。変換の設定が変わっていれば `config.stale` を記録し、
   キャッシュをリセット（`reset`）して、裏ですべての画像を変換し直します（`run` を 20 秒ずつ）。作り直しは同時に1つだけです
   （`.state/rebuild.lock`）。変換し直した画像から次世代版の配信に戻ります。まだの画像へのリクエストは、最初のリクエストと
   同じくその画像を変換します。

その間、`?setup` と `?status` に「キャッシュを作り直しています（n / m 枚）」と表示します。`'serve' => 'direct'` では
既存の次世代版を Apache が PHP を通さずに返すため、アップロードのあとに `?status` を開いて作り直しを始めてください（次世代版の
無い画像へのリクエストでも始まります）。`'background' => 'off'` のとき、または PHP からプログラムを起動できないサーバーでは、
リクエストのあとに作り直さず、古い次世代版を返し続けます。「今すぐ変換」を押してください。変換の設定が変わっていれば、
先にキャッシュをリセットしてから変換します。

## 配信：php か direct か {#serve}

| | `'serve' => 'php'`（既定） | `'serve' => 'direct'` |
|---|---|---|
| 次世代版を返すもの | `imagenext.php` | Apache（PHP を通さない） |
| 同じ名前で差し替えたオリジナル | 次のリクエストで変換し直す（それまではオリジナルを返す） | 「今すぐ変換」か cron が変換し直すまで古い次世代版を返す |
| PHP が動くのは | すべての画像のリクエスト | 次世代版（か印）がない画像だけ |
| cron | 任意（消したオリジナルの次世代版の削除、まだリクエストのない画像の変換） | 差し替えた画像のために推奨 |

`php` は、オリジナルの更新時刻が次世代版と違うことで差し替えに気づきます。更新時刻をまったく同じに保った差し替え
（時刻を保つコピー、`touch -r`）には PHP は気づきません。大きさが違えば、`imagenext-batch run`（cron・「今すぐ変換」）が
記録から気づきます（[運用](./operations#変換)）。

**サーバーが PHP を制限していなければ `php` を選んでください。** 画像のリクエストごとに短いスクリプトが動きます
（オペコードキャッシュにある config.php、数回の `stat`、データベースなし）。静的なファイルとの差は1ミリ秒に満たない
程度ですが、画像を送るあいだ PHP のプロセスを1つ使います。レンタルサーバーは PHP の同時実行数に上限を設けています
（PHP-FPM の `pm.max_children`、LiteSpeed や CloudLinux の「エントリープロセス」などの制限）。画像の多いページや
アクセスの集中で上限に達すると、応答が遅くなったり `503` / `508` のエラーになったりします。**そうしたサーバーや、同じ名前で
画像を差し替えることが少ないサイトでは `direct` を選び**、cron の行を追加するか、画像を差し替えたあとに「今すぐ変換」を
押してください。

`serve` を変えたら `.htaccess` のブロックを作り直してください。設定のページは古いブロックとして示します。

## 規則

設定のページが、あなたのパスに合わせたブロックを `# BEGIN image/next` と `# END image/next` のあいだに示します。
`'serve' => 'php'` では、除外したパスとドットで始まる部分を含む名前を除いて、存在する画像をすべて `imagenext.php` に
渡します。抜粋です。

```apache
RewriteCond %{REQUEST_METHOD} ^(?:GET|HEAD)$
RewriteCond %{REQUEST_FILENAME} -f
RewriteCond $1 !(?:^|/)\.
RewriteRule ^(.+\.(?:jpg|jpeg|png|gif))$ /imagenext/imagenext.php [NC,L]
```

Apache はディレクトリのアクセス制限（`Require`・Basic 認証・`<Files>`）をこの書き換えの前に確かめるので、保護された
ディレクトリの画像はこれまでどおり `401` / `403` になり、PHP には届きません。独自の書き換えの規則を持つ `.htaccess` が
あるサブディレクトリは引き渡されません（mod_rewrite は既定で親の規則を引き継がない）。その画像はこれまでどおり
Apache が次世代版なしで配信します。

ブロックは `[L]` で終わるので、その下の書き換えルールは、ブロックが引き渡した画像を見ません。拒否するだけのルール
（cPanel が書く、`RewriteCond %{HTTP_REFERER}` … `[F]` のホットリンク防止や `[G]`）は、ブロックの**上**に置いてください。
下にあると画像には効かなくなります。設定ページは、上にあるこうしたルールを受け入れ、それ以外のルールを誤りとします。
`'serve' => 'direct'` でも同じです。

`'serve' => 'direct'` では、既存の次世代版の配信は [Apache（.htaccess）](../guide/serve-apache) の形態と同じで、
すべての形式が済んでいれば（次世代版か印がある）オリジナルも Apache が返し、残りの画像のリクエストを `imagenext.php` に
回します。`/home/you/public_html` で `policy = 'webp'` の場合の抜粋です。

```apache
RewriteCond %{HTTP_ACCEPT} image/webp(?![^,]*;\s*q=0(?:\.0*)?\s*(?:,|$))
RewriteCond %{REQUEST_FILENAME} -f
RewriteCond "/home/you/public_html/imagenext/cache/$1.webp" -f
RewriteRule ^(.+\.(?:jpg|jpeg|png|gif))$ /imagenext/cache/$1.webp [NC,T=image/webp,E=IMAGENEXT_VARIANT:1,L]
# … すべての形式が済んでいればオリジナル …
RewriteCond %{REQUEST_FILENAME} -f
RewriteRule ^(.+\.(?:jpg|jpeg|png|gif))$ /imagenext/imagenext.php [NC,L]
```

これらの抜粋ではなく、設定のページが示すブロックを貼り付けてください。サブディレクトリにあるサイトの URL、`exclude`、
`direct` では `cache/` の絶対パス、`Vary: Accept`、`long_cache` を設定していれば Apache が返すものの `Cache-Control` も
含みます。`.htaccess` で確かめられるのは次世代版があるかどうかで、新しいかどうかではありません。そのため `direct` では、
オリジナルを同じ名前で差し替えても古い次世代版を返します（[運用](./operations#変換)）。

## 守られるファイル

`imagenext/.htaccess` が許可するのは、`imagenext.php` と、上の `direct` の規則を通って届く `cache/` の下の `.webp` / `.avif` の
ファイルだけです（`/imagenext/cache/…` を直接求める URL は、`REDIRECT_STATUS` の条件で拒否します）。
`imagenext/` のそれ以外はすべて拒否します：`config.php`、`bin/`、`.state/`（記録、`effective.toml`、ログ）、
`cache/` のほかのファイル。`config.php` は、`.htaccess` が無視される環境でも安全です。PHP が実行するだけで、
中身を送らないからです。`imagenext.php` 自身も画像（`.jpg`、`.jpeg`、`.jpe`、`.jfif`、`.png`、`.gif`）しか送りません。
どのような経路で呼ばれても、スクリプトやサイトのほかのファイルを送ることはありません。

::: warning .htaccess が無視されるサーバー
`.htaccess` が無視される環境（nginx と PHP-FPM、`AllowOverride None` の Apache）では、`.state/` をダウンロードできてしまいます。
ログには画像の一覧とサイトの絶対パスが含まれます。Web サーバー自身の設定で拒否するか
（nginx: `location ^~ /imagenext/.state/ { deny all; }`）、`state_dir` をドキュメントルートの外に設定してください。
設定のページの「テスト」ボタンで、ブラウザから確認できます。管理用トークンのハッシュは `.state/` には書かず、
`config.php` にだけ置きます。
:::

同じファイルが、`imagenext.php` に対して `ap_trust_cgilike_cl` を設定します（mod_env）。PHP-FPM などの FastCGI の環境では、
Apache 2.4.59 以降はこれが無いとスクリプトが送る `Content-Length` を捨ててチャンク形式で返します。`imagenext.php` は
どの画像も（範囲リクエストでは範囲ごとに）正確な長さを送るので、ブラウザや CDN には静的なファイルと同じく大きさが
伝わります。mod_env が無い環境でも画像は配信されます（チャンク形式のまま）。

## 保護されたディレクトリ

::: warning
次世代版はドキュメントルートの下にあります。ディレクトリを保護している場合（Basic 認証、IP アドレスの許可リスト、CMS の
ログイン）、その次世代版が `/imagenext/cache/members/a.jpg.webp` のように保護を迂回して取れてはいけません。生成する
`imagenext/.htaccess` はこうした直接のリクエストを拒否します。規則を手で書いたり変えたりするときは、この条件を残してください。
さらに、保護したディレクトリは `exclude` に入れるのが確実です。その画像はオリジナルのまま、同じ保護の下で配信されます。

```php
'exclude' => ['members/**'],
```

[保護されたディレクトリ](../operations/security#保護されたディレクトリ) を参照してください。
:::
