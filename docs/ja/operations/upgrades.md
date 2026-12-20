---
title: 更新とリセット
description: 更新したとき、変換の設定を変えたときに起きることと、キャッシュのリセット方法です。
---

# 更新とリセット

## image/next の更新

導入に使ったパッケージマネージャーで更新します（[インストール](../guide/install#更新)）。
既存の次世代版は、ふつうは更新しても有効なままです。キャッシュの構成を変えるリリースや、変換の結果を変える設定を
加えるリリースでは、リリースノートにその旨を書きます。
その場合は `imagenext-batch check` がリセットの必要を知らせます。imagenext-watch、imagenext-server、PHP、
モジュールの変換プログラムは、自分でリセットして変換し直します。`imagenext-batch` では `reset` のあと `run` を実行します。

エンコーダ（libwebp、libavif、aom）を更新しても、既存の次世代版は変換し直されません。符号化し直したい場合は
リセットしてください。

## キャッシュを共有する

パッケージは版もリリースも別々なので、1つのキャッシュを共有するパッケージ（モジュールと `imagenext-batch` など）は
たいてい版が異なります。揃える必要があるのは**キャッシュの構成**、つまり次世代版・印・記録の名前と書き方です。
その版は `<state_dir>/settings` と、各パッケージの `version` に表示されます。

- キャッシュの構成の版が同じなら、パッケージの版にかかわらず一緒に動きます。
- 構成はめったに変えず、変えるときはリリースノートにその旨を書きます。パッケージが自分でキャッシュを移行することは
  ありません。`imagenext-batch reset` を実行したときに、新しい構成で書き直されます。
- 知らない構成のキャッシュを見つけたパッケージは、オリジナルを配信して変換せず、`cache.layout` をログに書きます。
  誤ったものを配信することはありません。その構成を知っている版に更新してください。
- `imagenext-batch check` は、キャッシュの構成の版と、実行したパッケージの構成の版を表示します。

`imagenext-batch` でモジュールのキャッシュを扱う（`run`・`status`・`explain`・`reset`）には、モジュールが書いた
設定を渡します（[設定が変換プログラムに届くまで](../reference/configuration#設定が変換プログラムに届くまで)）。

```sh
imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

そのほかの組み合わせも、可能な限り互換性を保ちます。

## 変換の設定を変える

変換の設定（`policy`・`min_saving`・`extensions`・`icc`、`threads` を除く `webp`・`avif`）と上限
（`max_pixels`・`max_frames`・`min_size`・`max_size`・`compare_inode`）は結果を変えます
（[リセットが必要な設定](../reference/configuration#リセットが必要な設定)）。image/next はこれらのハッシュを
`<state_dir>/settings` に保存しており、変更すると次のように知らせます。

```text
$ imagenext-batch check
warning: the cache was built with other conversion settings; run `imagenext-batch reset`
```

リセットするまでは、既存の次世代版を配信し続けます（画像としては正しいためです）。
`imagenext-watch` は待ちません。変わった設定で起動すると `config.stale` を記録し、自分でキャッシュをリセットして、最初の棚卸しで
変換し直します（[運用](../watch/operations#設定を変えたら)）。
imagenext-server、モジュールの変換プログラム、PHP（`imagenext.php` と同梱の変換プログラム）も、自分でリセットして変換し直します。

## リセット

```sh
imagenext-batch reset          # 削除するものを示して確認を求める
imagenext-batch reset --yes
imagenext-batch run
```

`reset` は、`cache_dir` の下の次世代版（`*.<画像の拡張子>.webp` / `.avif`）とその印（`.none`）、`state_dir` の下の記録を削除します。
ほかのファイルには触れないので、キャッシュのディレクトリにサイトのファイルが同居していても、ほかに
失うものはありません。先に `imagenext-watch` と常駐プログラムを止めてください。削除の前にキャッシュを検査します。詳しくは
[システムに変更を加えるコマンド](../reference/system-changes)を参照してください。

変換し直している間はオリジナルを配信するので、表示が壊れることはありません。
