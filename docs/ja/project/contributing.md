---
title: 貢献の方法
description: image/next のビルド、テスト、貢献の方法です。
---

# 貢献の方法

コード、コメント、issue、プルリクエストはすべて英語で書きます。

## ビルドとテスト

```sh
git clone --recursive https://github.com/ideamans/imagenext
cd imagenext
cargo test --release
```

同梱のエンコーダは、git のサブモジュールから CMake でビルドします（Ninja があれば使い、x86 では `nasm` が
必要です）。

## どの変更でも守ること

- **信用できないバイト列を C のコードに解析させない。** デコーダは Rust、エンコーダは画素を受け取るだけです。
- **出力がブラウザでオリジナルと同じに見えること。** デコードや色の扱いを変えたら、[入力のばらつき](../conversion/variations)
  の表とそのテストを更新します。
- **参照エンコーダとの同等性。** エンコーダの設定は cwebp・gif2webp・avifenc に合わせ、同等性のテストで
  modernimage-lite と比べます。
- **キャッシュの構成は形態どうしの約束です。**

## 文書

このサイトは英語で先に書き、日本語のページはそのあとに合わせます。サイトは `docs/` にあります。

```sh
cd docs && bun install && bun run dev
```
