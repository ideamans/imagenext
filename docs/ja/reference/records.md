---
title: 記録と結果
description: image/next がオリジナルごとに記録する内容、4種類の結果、色とメタデータについて残す注記です。
---

# 記録と結果

形式ごとの結果は、常にファイルとして残します。次世代版か、中身が空の印（`photo.jpg.avif.none`）で、どちらも
更新日時をオリジナルにそろえます。記録のデータベースを使う場合は、オリジナルの指紋、形式ごとの結果、注記も記録します
（[ファイルが基本、記録で上乗せ](../guide/how-it-works#freshness)）。

```json
{
  "source": { "size": 175094, "mtime": 1764300000, "inode": 9123345, "device": 64769 },
  "webp": { "result": "adopted", "size": 28802 },
  "avif": { "result": "unsupported", "reason": "GIF cannot be converted to AVIF" },
  "converted_at": 1764300123,
  "notes": ["ExifDropped", "IccKept", "OrientationApplied(6)"],
  "digest": "5f0c…e81a"
}
```

## すべてのファイルを書き直すデプロイ {#deploys}

チェックアウトからのデプロイ（CI、`git clone`）では、すべてのファイルの更新時刻がチェックアウトの時刻になります。
`rsync -a` やコピーは、内容が変わっていないファイルも書き直します。するとオリジナルの更新時刻（と inode）が変わり、
デプロイのたびにすべての次世代版が古いものとみなされて、サイト全体を変換し直すことになります。

記録を使う場合、ワーカーは `digest`（変換の設定と、変換したオリジナルの SHA-256）を残します。サイズと `digest` が同じ
オリジナルが戻ってきたときは、次世代版と印の時刻を新しいものに合わせ、記録を更新するだけで、変換はしません
（debug のログに `convert.unchanged`）。ハッシュの計算はファイルを1回読むだけで、小さなサーバーでも 7,800 枚
（520 MB）で約2秒です（変換し直すと数時間）。内容が変わったオリジナル、`digest` がなかった頃の記録、
`records = "off"` のサイトは、これまでどおり変換します。

リクエストを受けて変換する形態（Apache モジュール、nginx モジュール、PHP）は、書き直された画像への最初のリクエストで
デプロイに気づきます。そのリクエストにはオリジナルを返し、レスポンスのあとに起動した変換プログラムが、その画像の時刻を合わせ、
続けて**デプロイが書き直したほかのすべてのオリジナル**の時刻を1回でまとめて合わせます（ログに `restamp.sweep`、
`<state_dir>/restamp.lock` を保持して行う）。時刻合わせには変換の枠を使わないので、1つのページの画像が同時に届いても
互いに待つことはなく、最初のリクエストから数秒でサイト全体が元どおりに配信されます。内容が変わったオリジナルは、
これまでどおりそれぞれのリクエストで変換します。`imagenext-batch run` と `imagenext-watch` はすべてのオリジナルを自分で
調べ、Web サーバーのローカルモードは画像ごとのリクエストで時刻を合わせます。

## 結果

| 結果 | ディスクに残るもの | 配信するもの |
|---|---|---|
| `adopted`（採用） | 次世代版 | 受け取れるクライアントには次世代版 |
| `rejected`（不採用） | 印 | オリジナル（次世代版が `min_saving` 以上小さくならなかった） |
| `unsupported`（対象外） | 印 | オリジナル（GIF から AVIF、HDR の PNG、4:1:1 の JPEG など） |
| `failed`（失敗） | 印 | オリジナル（壊れている、大きすぎる、読めない） |

どの結果も、オリジナルが変わるかリセットするまでやり直しません。記録を使わない場合、理由（`reason`）と注記は残らず、
結果だけが残ります。

## 注記

| 注記 | |
|---|---|
| `OrientationApplied(n)` | EXIF の回転を画素に適用した。 |
| `ExifDropped`・`XmpDropped` | メタデータを引き継がなかった。 |
| `IccKept` | RGB の ICC プロファイルを次世代版に埋め込んだ。 |
| `IccConvertedToSrgb(space)` | RGB・グレー・CMYK のプロファイルで画素を sRGB に変換した。 |
| `IccDropped(reason)` | プロファイルが画素に合わない、または不正だった（ブラウザも無視する）。 |
| `CmykWithoutProfile` | プロファイルのない CMYK の JPEG を、ブラウザと同じ単純な式で変換した。 |
| `PngColorChunksApplied` | PNG の `gAMA` と `cHRM` を、Chrome と同じく適用した。 |
| `PngGammaIgnored(g)` | `cHRM` のない PNG の `gAMA` を、Chrome と同じく適用しなかった。 |
| `CicpToIcc` | PNG の `cICP` チャンクを、埋め込みの ICC プロファイルにした。 |
| `GainMapDropped` | HDR のゲインマップを削除し、SDR の画像を変換した。 |
| `DepthReduced` | 16bit のサンプルを 8bit にした（WebP）。 |

## 確かめ方

```sh
imagenext-batch status
imagenext-batch explain /img/photo.jpg --accept 'image/avif,image/webp'
```
