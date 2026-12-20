---
title: "別のマシンで変換する"
description: "プログラムを一切実行できないホスティングでは、別のマシンの imagenext-batch で変換し、次世代版と生成した .htaccess をアップロードします。"
---

# 別のマシンで変換する

PHP からのプログラムの実行も、CGI も、cron も使えないホスティングでは、image/next はそこで変換できません。
その場合でも、手元のコンピューターで変換して、結果をアップロードできます。

## 1. サイトを写す

```sh
rsync -a you@host:public_html/ ./site/      # -a で更新日時を保つ
```

## 2. 手元で変換する

```toml
# batch.toml
root = "./site"
cache_dir = "./site/imagenext"
state_dir = "./state"   # 記録はここに残り、アップロードしない
```

```sh
imagenext-batch run --config batch.toml
imagenext-batch gen htaccess --config batch.toml --base / > ./site/.htaccess.imagenext
```

## 3. アップロードする

`site/imagenext/`（次世代版。`./state` の記録は手元に残します）をアップロードし、規則をホスティングの `.htaccess`
に取り込みます。

## 鮮度を保つ

ホスティングは次世代版がある限りそれを配信するので、画像を変えたら3つの手順を繰り返してください。コピーでは更新
日時を保ってください（`rsync -a`）。保たないと、すべての画像が変換し直しになります。
