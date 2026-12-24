---
title: "PHP（レンタルサーバー）"
description: "レンタルサーバー向けの imagenext-php。.htaccess が画像のリクエストを PHP に渡し、PHP が最新の次世代版かオリジナルを返して、同梱の変換プログラムを裏で起動します。"
---

# PHP（レンタルサーバー）

Apache の `.htaccess` には、リクエストを PHP のスクリプトに渡す規則を書けます。これは Web サーバーの標準の機能で、
CMS も使っています。`imagenext-php` は、画像の手前に小さなスクリプトを置きます。画像のリクエストごとに WebP 版が
JPEG 版と同じだけ新しいかを確かめ、対応ブラウザには WebP 版を、そうでなければ JPEG 版を返し、そのあとで WebP 版を
作ります。同じ名前で差し替えた画像も、次のリクエストで変換し直します。

フォルダをアップロードするだけで使えるので、パッケージの導入や常駐プログラムが許されないレンタルサーバーに向いています。
AVIF 版も同じ仕組みで作れます（[変換の方針](../guide/policies)）。このマニュアルでは、WebP 版と AVIF 版をまとめて
**次世代版**、元の画像を **オリジナル** と呼びます。

## 構成

![PHP の構成図](/figures/ja/php/1-01.webp)

1. ブラウザが画像をリクエストします。
2. Apache は `.htaccess` の規則で、画像のリクエストをすべて `imagenext.php` に渡します。
3. `imagenext.php` はオリジナルと WebP 版の更新時刻を比べ、どちらかを読みます。WebP 版が最新でブラウザが WebP に
   対応していれば WebP 版を、そうでなければ JPEG 版です。
4. WebP 版か JPEG 版を Apache 経由で返します。
5. WebP 版がないか、オリジナルより古いときは、応答を送り終えてから `imagenext.php` が同梱の `imagenext-batch` を
   その画像のために起動します。
6. `imagenext-batch` がオリジナルを読み、WebP 版を書きます。次のリクエストからは `imagenext.php` が WebP 版を返します。

`imagenext.php` と `imagenext-batch` は、アップロードする1つのフォルダに入っています。

*青い太枠が image/next、それ以外は既存のものです。*

<a href="/animations/ja/php.html" target="_blank" rel="noopener">アニメーションで見る</a> ・ <small>アイコン：<a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a>（CC BY 4.0）</small>

## メリットとデメリット

**メリット**

- .htaccess と PHP だけで動くため、共用のレンタルサーバーにも導入できます
- 新しい画像は、最初のリクエストで変換が始まります
- 同じ名前で差し替えた画像も、次のリクエストで変換し直します。そのための cron は要りません

**デメリット**

- Apache（.htaccess）が前提です
- PHP からプログラムを起動できる必要があります
- 画像のリクエストごとに PHP が動きます。静的なファイルより少し遅く、レンタルサーバーの PHP の同時実行数の制限にも
  数えられます。制限が低いサーバーでは、`'serve' => 'direct'` にすると既存の次世代版を PHP なしで Apache が返します。
  その代わり、差し替えた画像は cron を待ちます（[設定](./configuration#serve)）

## 向いている場合

- Apache と `.htaccess` と PHP が使えるレンタルサーバー。
- PHP からプログラムを起動できる（`proc_open`）のが理想です。できない場合は、cron か
  [CGI と Web cron](../batch/cgi) が変換します。

変換は画像への最初のリクエストで始まるので、新しくアップロードした画像も予約なしで変換されます。

## 必要なもの

| | |
|---|---|
| Apache | `mod_rewrite`、`AllowOverride FileInfo` |
| PHP | 7.4 以降（7.4 と 8.3 で動作を確認しています） |
| Linux x86_64 / aarch64、FreeBSD amd64 | アップロードしたバイナリを実行できること（zip にはプラットフォームごとのバイナリが入っており、`imagenext.php` がホスティングに合うものを選ぶ） |

## 導入

<https://pkg.imagenext.net/download/imagenext-php/latest/> から `imagenext-php_<版>.zip` を取得して展開し、`imagenext/` フォルダをドキュメントルートにアップロードします。管理用のトークンの設定と `.htaccess` の規則の追加は [はじめかた](./get-started) にあります。

## 詳しい流れ

画像のリクエストはすべて PHP に届きます。PHP は時刻を比べて次世代版かオリジナルを返し、必要なら変換を起動します。

```d2 PHP の流れ：最初のリクエストで変換を起動し、以後は imagenext.php が次世代版を返す
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "ブラウザ"
w: "Apache\n（.htaccess）"
p: "imagenext.php" {class: inx}
x: "imagenext-batch\n（同梱）" {class: inx}
d: "ディスク\n（オリジナル・次世代版）"

"① 最初のリクエスト": {
  b -> w: "GET /img/a.jpg"
  w -> p: "引き渡し"
  p -> d: "a.jpg.webp は\na.jpg と同じだけ新しい？"
  d -> p: "いいえ"
  p -> b: "200 JPEG（オリジナル）"
  p -> x: "応答のあとに\na.jpg を変換"
}
"② 変換": {
  x -> d: "オリジナルを読む"
  x -> x: "変換"
  x -> d: "a.jpg.webp を書き込み"
}
"③ 次のリクエスト": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> p: "引き渡し"
  p -> d: "a.jpg.webp は\na.jpg と同じだけ新しい？"
  d -> p: "はい"
  p -> b: "200 WebP"
}
```

*太枠が image/next、それ以外は既存のものです。* *図をクリックすると原寸で開きます。*

## 処理の詳細

1. `.htaccess` は、存在する画像への `GET` / `HEAD` のリクエストを `imagenext.php` に渡します。除外したパスと、
   ドットで始まる部分を含む名前は渡さず、これまでどおり Apache が配信します。ディレクトリのアクセス制限（`Require`・
   Basic 認証）は引き渡しの前に確かめるので、保護された画像は保護されたままです。
2. `imagenext.php` はオリジナルと次世代版（またはその印）を `stat` します。次世代版は、更新時刻がオリジナルと
   等しいあいだ最新です。クライアントが受け取れる最新の次世代版を、なければオリジナルを返します。`Vary: Accept`・
   `ETag`・`Last-Modified`・`304`・範囲リクエストは Apache と同じように扱い、変換待ちのあいだは短いキャッシュ
   （`short_cache` を設定した場合）を付けます。
3. 応答を送り終えると、`imagenext.php` がその画像のために同梱の `imagenext-batch convert` を起動します（同時に最大
   `jobs` 件）。新しい画像も、同じ名前で差し替えた画像も同じです。リクエストから得た画像のパスは変換プログラムの
   標準入力で渡し、コマンドラインには載せません。
4. 設定のページの「今すぐ変換」や cron は `imagenext-batch run` を実行し、リクエストを待たずにすべての画像を変換し、
   消したオリジナルの次世代版を削除します。

`'serve' => 'direct'` では、既存の次世代版は `.htaccess` が直接配信し、残りだけが PHP に届きます。この場合、同じ名前で
差し替えたオリジナルは「今すぐ変換」か cron が変換し直すまで古い次世代版のままです（[設定](./configuration#serve)）。

PHP が画像をデコード・符号化することはありません。同梱のバイナリが行います。共通の詳細は
[しくみ](../guide/how-it-works) を参照してください。

次は [はじめかた](./get-started) です。
