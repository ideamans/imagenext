---
title: image/next とは
description: すべての小規模サイトを次世代画像に。image/next は、Web サーバーの特徴に合わせた6つの形態で、画像を WebP / AVIF で配信するオープンソースプロジェクトです。
---

# image/next とは

**すべての小規模サイトを次世代画像に**

image/next は、小規模な Web サーバーやレンタルサーバーが、画像を次世代画像フォーマットで配信できるようにするための
オープンソースプロジェクトです。Web サーバーの特徴に合わせて6つの形態を用意しています。インストールするだけで、
従来のフォーマットよりはるかに軽量な WebP / AVIF で画像を配信します。

image/next は、Web サイトが JPEG・PNG・GIF の代わりに **WebP と AVIF** を配信するようにします。
HTML も画像の URL も変更する必要はありません。

```text
GET /img/photo.jpg            Accept: image/avif,image/webp,*/*
→ 200  Content-Type: image/webp   Vary: Accept   （175 KB ではなく 28 KB）

GET /img/photo.jpg            Accept: image/png,*/*      （古いブラウザ）
→ 200  Content-Type: image/jpeg   Vary: Accept   （オリジナル）
```

同じ URL に対して、ブラウザが受け取れる中で最も軽い形式を返します。ページや CMS、テンプレートは
そのままで構いません。

## 1つのコア、多くの形態

サイトの運用形態はさまざまです。nginx の VPS、`.htaccess` と PHP しか使えないレンタルサーバー、
IIS の Windows、オリジンの前に置いた CDN などです。image/next は、同じ変換コアをそれぞれに合った形で
提供します。

| 形態 | 対象 |
|---|---|
| [バッチ処理](../batch/) | cron やデプロイで動かす `imagenext-batch` ＋ 同じく Web サーバーによる分岐。レンタルサーバーでも使える |
| [PHP](../php/) | `.htaccess` と PHP が使えるレンタルサーバー向けの `imagenext-php` |
| [監視サービス](../watch/) | 画像の変化に合わせて変換するサービス `imagenext-watch` ＋ Apache・nginx・IIS など Web サーバーによる分岐 |
| [Apache モジュール](../apache-module/) | `dnf` / `apt` で導入する `mod_imagenext` |
| [nginx モジュール](../nginx-module/) | `dnf` / `apt` で導入する `ngx_imagenext` |
| [Web サーバー](../server/) | Web サーバーの裏、または CDN とオリジンの間で動く `imagenext-server` |

どの形態も同じ [設定](../reference/configuration) を、それぞれのホストの設定の書き方で受け付け、同じ
[キャッシュの構成](../reference/cache-layout) を使います。そのため、変換し直すことなく形態を
乗り換えられます。
形態ごとに、概要から運用までの文書があります。[導入形態の選び方](./choose-a-form) から始めてください。

## 約束すること

- **画像の見た目が変わりません。** 回転、色のプロファイル（CMYK や広色域を含む）、透過を正しく扱い、
  WebP・AVIF がブラウザでオリジナルと同じに見えるようにします。忠実に変換できない入力は変換しません。
  [入力のばらつき](../conversion/variations) を参照してください。
- **軽くなったものだけを配信します。** 次世代版はオリジナルより 5% 以上（設定で変更可能）小さい場合だけ使い、
  そうでなければオリジナルを配信します。
- **差し替えたオリジナルに古い次世代版を返しません。** 鮮度は、PHP とモジュールや常駐プログラムの形態ではリクエストの
  たびに、監視サービスでは変更の数秒後に、バッチ処理では一括変換のたびに確かめます。
- **信用できない画像は、メモリ安全な Rust でデコードします。** C のエンコーダ（libwebp・libavif・aom）が
  受け取るのは、デコード済みの画素だけです。

## 対象外のこと

- **分散構成。** image/next は、ローカルのファイルシステムを持つ1台のサーバーが対象です。
  NFS・SMB・EFS で複数台が共有するキャッシュには対応しません。
- **大規模なサーバーと、不特定多数のユーザーが画像をアップロードできるサイト。** 変換にはサイトを配信するサーバー自身の
  メモリと CPU を使い、アップロードされる画像によっては大量に消費します。利用は推奨しません。
  [セキュリティに関する注意](../operations/security-notes) を参照してください。
- **画像のリサイズ。** 形式を変換するだけで、縮小や切り抜きはしません。
- **`Vary` を扱えない CDN。** [CDN と Vary](./cdn) を参照してください。

image/next は [MIT ライセンス](../project/license) のオープンソースです。
