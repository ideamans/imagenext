---
title: 変換の方針
description: webp・avif・smallest の選び方と、quality と min_saving によって配信する次世代版が決まるしくみです。
---

# 変換の方針

`policy` で、どの形式を作るかを決めます。

| 方針 | 作る形式 | GIF | 変換の速さ | サイズの目安 |
|---|---|---|---|---|
| `webp`（既定） | WebP | 変換する（アニメーション WebP） | 速い | JPEG より 25〜35% 小さい |
| `avif` | AVIF | そのまま配信 | 遅い | JPEG より 40〜50% 小さい |
| `smallest` | WebP と、小さい場合は AVIF | WebP のみ | 最も遅い（両方を符号化） | AVIF 対応ブラウザには2つのうち小さい方 |

AVIF を受け取れるブラウザは WebP も受け取れるので、`webp` なら最も安い変換でほぼすべての訪問者に
届きます。変換の時間より転送量を優先するなら `avif`、サーバーが両方のエンコーダを回せるなら
`smallest` を選んでください。

::: warning 小さなサーバーでは
AVIF の符号化は、WebP よりはるかに多くの CPU とメモリを使います。私たちの測定では、4,900万画素の写真1枚の変換に、
AVIF で約 1 GB、WebP で約 240 MB を使いました。同時に変換するのは `jobs` 枚です。レンタルサーバーや小さな VPS では
`webp` と `jobs = 1` のままにしてください。`avif` や `smallest` は、メモリに余裕のあるサーバーでだけ有効にしてください。
サイトの画像の大きさと、それによって変換に要るメモリは、サイト側の責任です。
:::

## 採否：軽くなったものだけ

次世代版は、オリジナルより `min_saving` 以上小さい場合だけ残します。

```toml
min_saving = 0.05   # 5%
```

すでによく圧縮された JPEG や小さな PNG は、十分に小さくならないことがよくあります。それらは
**不採用** として記録し、オリジナルを `Vary: Accept` なしで配信します。

## `smallest`

両方の形式を符号化します。**WebP は常に残し**（オリジナルより `min_saving` 以上小さい場合）、**AVIF は WebP より
小さい場合だけ残します**。そうでなければ AVIF は不採用の次世代版と同じく空の印（`a.jpg.avif.none`）になり、ログには
`rejected`、`reason` に「larger than the webp」と出ます。同じ大きさなら WebP だけを残します。AVIF が答えとは
限りません。画像によっては、特に小さく平坦な図版では WebP の方が小さくなります。

このため、AVIF を受け取れるブラウザには2つのうち小さい方を、WebP しか受け取れないブラウザにも WebP を返します。
どの形態でも同じファイルを配信します。設定だけの規則（`gen nginx`・`gen htaccess`・`gen iis`・`'serve' => 'direct'` の
PHP 版の `.htaccess`）はファイルの有無で選ぶので大きさを比べられませんが、AVIF を先に試し、AVIF は小さい場合にしか
ありません。これらの規則の「AVIF があれば AVIF」は「AVIF の方が小さければ AVIF」という意味になります。

## 画質

```toml
[webp]
quality = 80          # cwebp -q。JPEG（lossless_png = false なら PNG も）
lossless_png = true   # PNG は画素がそのまま。false にすると非可逆で、写真に近い PNG では小さい

[avif]
preset = "balanced"   # balanced | compact | fast
quality = 60          # avifenc -q
```

これらの例は TOML（バッチ処理と Web サーバー）です。Apache・nginx モジュールと PHP は、同じ設定をそれぞれの書き方で
書きます（[設定](../reference/configuration#形態ごとの書き方)）。
設定は `cwebp` と `avifenc` に合わせています。[形式とエンコーダ](../conversion/) を参照してください。
GIF は `gif2webp` と同じく、必ず可逆の WebP になります。

## 方針を変えるとき

バッチ処理では、変換の設定を変えても既存の次世代版は変換し直されません。`imagenext-batch check` が、キャッシュが別の設定で
作られたことを知らせます。`imagenext-batch reset` を実行してから `imagenext-batch run` を実行して
ください。監視サービス・PHP・モジュール・Web サーバーは自分でキャッシュを作り直します。[更新とリセット](../operations/upgrades) を参照してください。
