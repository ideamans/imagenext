---
title: 色と回転
description: image/next が回転を画素に適用する理由、保持または変換する ICC プロファイル、icc の設定です。
---

# 色と回転

## 回転

カメラは写真を横向きに保存し、回転を EXIF に記録します。ブラウザはそれを適用します。image/next は
符号化の前に回転を画素に適用し、EXIF を削除するので、次世代版はどのブラウザでも正しい向きになります。
デコード済みの画素の回転は無劣化です。

PNG も EXIF（`eXIf`）を持てます。チャンクが画像データより前にあれば Safari と Chromium が適用するので、
image/next も同じようにします。

## ICC プロファイル

| オリジナルのプロファイル | 次世代版 |
|---|---|
| RGB（sRGB、Display P3、Adobe RGB など） | プロファイルを保持（`icc = "keep"`）、または画素を sRGB に変換（`icc = "convert-to-srgb"`） |
| グレー | 画素を sRGB に変換し、プロファイルなし（WebP にはグレーの形式がない） |
| CMYK | 画素を sRGB に変換し、プロファイルなし（WebP と AVIF は RGB） |
| 不正、または画素と色空間が合わない | 削除（ブラウザも無視する） |

### `keep` か `convert-to-srgb` か

- `keep`（既定）は、カラーマネジメントを行うブラウザで広色域の写真（iPhone の写真は Display P3）を
  そのまま保ちます。
- `convert-to-srgb` は、埋め込みのプロファイルを無視するブラウザも含めて、どのブラウザでも同じ見た目に
  します。代わりに sRGB の範囲を超える色は切り詰められます。

プロファイルの解析と適用は、Rust で書かれたカラーマネジメントのライブラリ moxcms が行います。

## PNG の色のチャンク

ICC プロファイルがない場合、PNG は `cICP`、`sRGB`、または `gAMA` ＋ `cHRM` で色を表すことがあります。
image/next は PNG 第3版の優先順位（cICP > iCCP > sRGB > gAMA/cHRM）と、`gAMA` ＋ `cHRM` についての
Chrome の動作に従います。HDR の PNG（PQ または HLG の cICP）は変換しません。
