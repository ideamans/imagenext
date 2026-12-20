---
title: "はじめかた"
description: "imagenext-php をアップロードし、ブラウザから設定を確かめ、.htaccess に規則を加えて既存の画像を変換する手順です。"
---

# はじめかた

## 1. アップロード

`https://pkg.imagenext.net/download/imagenext-php/latest/` から `imagenext-php_<版>.zip` を取得して
（[インストール](../guide/install#アーカイブ)）展開し、`imagenext/` フォルダをドキュメントルートにアップロードします。

```text
/public_html/
├── .htaccess
└── imagenext/
    ├── imagenext.php
    ├── config.php               ← 設定（PHP の配列）
    ├── .htaccess                ← imagenext.php と次世代版だけを許可する
    ├── bin/                     ← 同梱の変換プログラム（プラットフォームごとに1つ）
    │   ├── linux-amd64/imagenext-batch
    │   ├── linux-arm64/imagenext-batch
    │   └── freebsd-amd64/imagenext-batch
    ├── cache/                   ← 次世代版（初めて使うときに作る）
    └── .state/                  ← 記録、ロック、ログ（初めて使うときに作る）
```

- `imagenext/.htaccess` もアップロードしてください。FTP クライアントによっては、ドットで始まる名前のファイルを隠します。
- `bin/` はバイナリモードでアップロードします。FTP クライアントが実行権限を外しても、ホスティングが許せば
  `imagenext.php` が付け直します（`0755`）。付け直せない場合は設定のページにそう表示します。
- `imagenext.php` はホスティングに合うバイナリ（Linux の x86_64 か aarch64、FreeBSD の amd64）を選びます。
  ほかのものは使わないので、アップロードしなくても構いません。

## 2. 管理用のトークンを設定する

設定と状況のページにはトークンが必要です。`https://example.com/imagenext/imagenext.php?setup` を開くと、
`config.php` にトークンがないあいだは、新しいトークンと `config.php` に書く行を表示します（パソコンやホスティングの
シェルに `imagenext-batch` があれば、`imagenext-batch gen admin-token` でも同じものが得られます）。

トークンは設定のページで入力するので控えておき、その行を `imagenext/config.php` の空の `admin_token_sha256` と
置き換えて、`config.php` をアップロードし直します。

```php
<?php
return [
    'admin_token_sha256' => 'b52a...04',
    'policy'             => 'webp',
];
```

ルートは `imagenext/` の1つ上のディレクトリ、次世代版の置き場所は `imagenext/cache/` なので、ほかに必須の設定は
ありません。ほかの設定は [設定](./configuration) を参照してください。

## 3. ホスティングを確かめる

`https://example.com/imagenext/imagenext.php?setup` を再読み込みしてトークンを入力します。ホスティングで許されて
いること（同梱のバイナリの実行、PHP からのプログラムの起動、`open_basedir`、空き容量）を表示し、あなたのパスに
合わせた `.htaccess` のブロックと cron の行を示します。

## 4. 規則を加える

ブロックを `/public_html/.htaccess` の **先頭** に、CMS の規則より前に貼り付けてください（ファイルがなければ
作ります）。設定のページを再読み込みすると、ブロックが最新のまま置かれているか、ほかの規則より後ろにあるかを
表示します。`serve`・`policy`・`extensions`・`exclude`・`cache_dir`・`short_cache`・`long_cache` を変えたら、生成し直して
ください。

このブロックは画像のリクエストをすべて `imagenext.php` に渡し、`imagenext.php` が最新の次世代版かオリジナルを返します。
PHP の同時実行数の制限が低いサーバーでは、先に `'serve' => 'direct'` にしてください。既存の次世代版を Apache が
直接返します（[配信：php か direct か](./configuration#serve)）。

## 5. 既存の画像を変換する

設定のページの「今すぐ変換」が、すべて変換し終えるまで短い区切りで一括変換を実行します。

## 6. 確認

設定のページの「テストする」が、ブラウザから変換済みの画像を取得し、`config.php` と `.state/` が配信されないことを
確かめます。コマンドなら次のとおりです。

```sh
curl -sI -H 'Accept: image/webp' https://example.com/img/photo.jpg | grep -i -E 'content-type|vary'
```

以後、新しい画像は最初のリクエストで変換されます。

## 7. cron の行を加える（任意）

同じ名前で差し替えた画像には何も要りません。次のリクエストが次世代版の方が古いことに気づき、変換し直します。
cron は、まだリクエストのない画像を変換し、消したオリジナルの次世代版を削除します。ほとんどのレンタルサーバーでは、
コントロールパネルで cron を使えます。設定のページが示す行を登録してください。cron はドキュメントルートではなく
ホームディレクトリで動くので、行は絶対パスで書きます（プラットフォームはサーバーに合わせます）。

```sh
*/15 * * * * /home/you/public_html/imagenext/bin/linux-amd64/imagenext-batch run --quiet --max-time 50s --config /home/you/public_html/imagenext/.state/effective.toml
```

`effective.toml` は `imagenext.php` が `config.php` から書くファイルで、設定のページを一度開けばできています。

::: tip `'serve' => 'direct'` では、差し替えた画像のために cron が要ります
このとき Apache は次世代版がある限りそれを返します（`.htaccess` で確かめられるのはファイルがあるかどうかだけで、
オリジナルより古いかどうかは確かめられません）。そのため新しい `photo.jpg` を古いものに上書きでアップロードすると、
cron か設定のページの「今すぐ変換」が変換し直すまで、WebP を受け取るブラウザには古い絵が出続けます。
:::

次は [設定](./configuration) です。
