---
title: トラブルシューティング
description: image/next でよくある問題と、原因の調べ方です。
---

# トラブルシューティング

## まず確かめること

```sh
imagenext-batch check --web-user www-data
imagenext-batch explain /img/photo.jpg --accept 'image/avif,image/webp'
curl -sI -H 'Accept: image/avif,image/webp' https://example.com/img/photo.jpg
```

FreeBSD の基本システムには `curl` がありません。先に `pkg install curl` を実行してください（`fetch` は `Accept` ヘッダーを送れません）。

## 次世代版が配信されない

| 症状 | 原因 |
|---|---|
| `explain` が `original; not converted yet` と表示する | 変換が動いていません。`imagenext-batch run` を実行するか、`imagenext-watch` や常駐プログラムが動いているか確かめてください。 |
| `explain` が `rejected` と表示する | 次世代版が `min_saving` 以上小さくなりませんでした。よく圧縮された画像や小さな画像では想定どおりの動作です。 |
| `explain` は次世代版と表示するのに、`curl` ではオリジナルが返る | Web サーバーの設定が有効になっていない（設定だけの形態）か、その場所でモジュールが無効です。 |
| `Content-Type: application/octet-stream` になる | Web サーバーが `.avif` や `.webp` を知りません。MIME タイプを加えてください。 |
| モジュール：すべてオリジナルが返り、エラーログにエラーがある | Web サーバーのユーザーがキャッシュか状態のディレクトリに書き込めません。[権限](./#権限) を参照してください。RHEL 系では [SELinux](#selinux-denies-access) も確かめてください。 |
| 何も変換されず、ログに `disk.low` がある | 空き容量が `min_free` を下回っています。[空き容量が足りない](#disk-space-is-low)を参照してください。 |

## オリジナルを差し替えたのに古い画像が出る

設定だけの形態は、次世代版のファイルがある限りそれを配信します。`imagenext-watch` は変更の数秒後に置き換えます（サービスが
動いているか確かめてください）。バッチ処理では、デプロイのあとに `imagenext-batch run` を実行してください。モジュールと常駐プログラムは、リクエストのたびに確かめます。

## 表示できないはずの AVIF がブラウザに届く

共有のキャッシュ（CDN）が `Accept` で応答を分けていません。[CDN と Vary](../guide/cdn) を参照してください。

## `unsupported file system` と表示される

キャッシュか状態のディレクトリが NFS・SMB などのネットワークのファイルシステムにあります。ローカルのディレクトリを使ってください。

## 変換が遅い、CPU を使いすぎる

`policy = "webp"` にする、`jobs = 1` のままにする、または AVIF の `fast` プリセットを使ってください。
レンタルサーバーでは `--max-time` で短く区切って変換してください。[負荷を抑える](./#負荷を抑える)を参照してください。

## `convert.failed` に `given up` と記録される {#given-up}

この画像の変換中に、プロセスが3回終了しました。多くはメモリ不足（`journalctl -k | grep -i oom` で確認できます）か、
レンタルサーバーの制限によるものです。オリジナルを配信し、この画像の変換は繰り返しません。画像を小さくする、`max_pixels` を
下げる、メモリを増やすなどの対処をしてから、画像を差し替えるか、`imagenext-batch reset` でキャッシュを作り直してください。
変換の設定を変えたときも、もう一度変換します。

## SELinux がアクセスを拒否する {#selinux-denies-access}

RHEL 系のシステムで、モジュールや PHP がキャッシュに書き込めない、または同梱の変換プログラムを起動できず、
監査ログ（`ausearch -m avc -ts recent`）に拒否が記録されています。`check` は、SELinux による拒否を原因の候補として
報告します。パッケージは `/var/lib/imagenext` と変換プログラムのためのポリシーモジュールを入れます。別の場所に移した
`cache_dir` や `state_dir` には、ラベルを付けてください。

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

[インストール](../guide/install#selinux)を参照してください。

## 空き容量が足りない {#disk-space-is-low}

ログの `disk.low` は、`cache_dir` のあるファイルシステムの空き容量が `min_free`（既定 `"1GB"`）を下回ったことを示します。
変換をせず、オリジナルを配信しています。`status` で空き容量を確かめられます。容量を空けるか `min_free` を下げれば、
変換は自動的に再開します（`disk.ok`）。

## 古いロックが残っている

ロックが保持されているため、`imagenext-batch run` が終了コード `3` で終わります。保持していたプロセスが異常終了した
のであれば、何もする必要はありません。5分更新のないロックは引き継がれ、同じホストでプロセスがもう存在しないロックは
すぐに引き継がれます（ログに `lock.stale`）。run や `imagenext-watch` が作業している間は `worker.lock` を削除しないで
ください。[ロック](../reference/cache-layout#ロック)を参照してください。

## 記録のデータベースが壊れた

配信はファイルによる判断で続きます（ログに `store.error`）。ただし LMDB はファイルをメモリに直接マップして読むため、壊れ方に
よってはモジュールの動いている Web サーバーのプロセスが異常終了することがあります。確かめてリセットしてください。

```sh
imagenext-batch check          # 壊れたデータベースを報告する
imagenext-batch reset --yes    # 次世代版・印・記録を削除する
imagenext-batch run            # またはリクエストに合わせて変換し直す
```

それまでの間、記録を使わずに配信するには `records` を `off` にしてください（TOML では `records = "off"`）。

## Windows：次世代版を置き換えられなかった

IIS かウイルス対策ソフトがファイルを開いていました。書き込む側は数秒の間に数回やり直し（`convert.retry`、debug）、
だめなら `convert.failed` を記録して、次のリクエストか棚卸しに任せます。同じファイルで繰り返し失敗する場合は、
ウイルス対策ソフトがキャッシュを検査していることが多いので、`cache_dir` をリアルタイム検査の対象から外してください。
