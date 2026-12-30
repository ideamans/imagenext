---
title: 形式とエンコーダ
description: image/next が同梱するエンコーダ、再現している cwebp・gif2webp・avifenc の設定、AVIF のプリセットです。
---

# 形式とエンコーダ

image/next は libwebp 1.6.0、libavif 1.4.1、aom 3.13.2 を、版を固定したソースからビルドして同梱します。
入力の画像はメモリ安全な Rust（zune-jpeg、png、gif）でデコードし、C のエンコーダが受け取るのは
デコード済みの画素だけです。

## 入力と出力

| 入力 | WebP | AVIF |
|---|---|---|
| JPEG（ベースライン、プログレッシブ、グレー、CMYK / YCCK） | 非可逆 | ✓ |
| PNG（1〜16bit、グレー、パレット、透過、Adam7） | 可逆。`lossless_png = false` で非可逆 | ✓（16bit は 12bit の AVIF になる） |
| GIF（静止・アニメーション） | 可逆、アニメーション | 対象外（そのまま配信） |
| APNG | 対象外 | 対象外 |

## 対応するコマンドライン

設定は参照ツールのものを使い、modernimage-lite で実績のある使い方に合わせています。

| 設定 | 対応するコマンドライン |
|---|---|
| WebP、JPEG | `cwebp -q <quality> -metadata icc -mt` |
| WebP、PNG（既定） | `cwebp -lossless -metadata icc -mt` |
| WebP、`lossless_png = false` の PNG | `cwebp -q <quality> -metadata icc -mt` |
| WebP、GIF | `gif2webp -mt` |
| AVIF `balanced` | `avifenc -q Q -s 6 --yuv 444 --cicp 1/1/1 --autotiling -a tune=ssimulacra2` |
| AVIF `compact` | `avifenc -q Q -s 0 -d 10 --yuv 444 --cicp 1/1/1 --autotiling -a tune=ssimulacra2` |
| AVIF `fast` | `avifenc -q Q -s 9 --yuv 420 --cicp 1/13/6 --autotiling -a tune=ssimulacra2` |

JPEG のデコーダが異なるため、出力はこれらのツールに近いものの、バイト単位で同じではありません。
[画質と同等性](./quality) を参照してください。

## AVIF のプリセット

| プリセット | 速度 | 色差 | ビット深度 | 使いどころ |
|---|---|---|---|---|
| `balanced` | 6 | 4:4:4 | 元の画像に合わせる（16bit の PNG は 12） | 既定 |
| `compact` | 0（最も遅い） | 4:4:4 | 10 | 削減量を最大にしたいとき、事前の一括変換 |
| `fast` | 9 | 4:2:0 | 元の画像に合わせる | 非力なサーバー、大量の未変換分 |

3つのプリセットは、[AVIFで画像圧縮するときの最良設定テンプレ](https://qiita.com/fukushima1981/items/fc714da2784c30ecc2e0)（福嶋 慶繁、Qiita、2025-12-19）の
テンプレートに基づいています。`balanced` はバランス型、`compact` は最大圧縮型、`fast` は最速圧縮型にあたります。品質は記事の
`-q 80` ではなく、設定した値を使います。

| 記事 | image/next |
|---|---|
| `--nclx 1/1/1`、`-a tune=11` | `--cicp 1/1/1`、`-a tune=ssimulacra2`：libavif 1.4 での名前で書いた同じ設定 |
| `-j 16` | `avif` → `threads`（`0` のとき `balanced` と `fast` は 16、`compact` は CPU の数） |
| 最大圧縮型に `--autotiling` はない | `compact` は `--autotiling` を加えます。大きな画像をタイルに分け、並列に符号化できるようにするためです |
| 最速圧縮型の `--tilerowslog2 6 --tilecolslog2 6` | `fast` では `--autotiling` を使う。最大 64×64 のタイルに分割しても速くならず、ファイルが大きくなるうえ、512 個を超えると aom が異常終了するため |
| 最速圧縮型に色の指定はない | `--cicp 1/13/6`。指定がないときに avifenc が選ぶ値です |

## メタデータ

ICC プロファイルは保持します（変換する場合もあります。[色と回転](./color) を参照）。EXIF と XMP は削除する
ので、公開する画像から撮影位置の GPS も取り除かれます。
