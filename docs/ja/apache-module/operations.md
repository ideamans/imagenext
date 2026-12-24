---
title: "運用"
description: "mod_imagenext の運用：同梱の変換プログラム、ディスクの空き、権限、SELinux、ログ、再読み込み、更新、削除、トラブルシューティングです。"
---

# 運用

## 変換

- モジュールはオリジナルを返したあと、同梱の変換プログラム（`/usr/libexec/imagenext/apache/imagenext-convert`）を
  その画像のために起動します。変換プログラムは低い優先度（`nice 10`）で変換して終了します。同時に動くのは最大
  `jobs`（`ImageNextJobs`）件で、同じ画像を同時に二重に変換することは通常ありません（[ロック](../reference/cache-layout#ロック)）。空きがなければ起動せず、その画像への
  あとのリクエストで改めて変換します。変換プログラムが異常終了して残った枠は、5分間更新されなければ、またはそのプロセスが
  もう存在しなければすぐに、引き継ぎます。
- 画像の内容を変えずに書き直す**デプロイのあと**（チェックアウト、`rsync -a`）は、そのうち1枚への最初のリクエストで、空きが
  なくても変換プログラムを起動します。変換プログラムはその画像と、デプロイが書き直したほかのすべての画像の時刻を、変換せず、
  枠も使わずに1回で合わせます（ログに `restamp.sweep`。[デプロイ](../reference/records#deploys)）。数秒でサイト全体が元どおりに
  配信されます。
- 変換プログラムはサイトの設定を `<state_dir>/effective.toml` から読みます。このファイルはモジュールが、設定が変わったときは変換プログラムを起動する前にも、起動時と再読み込みの
  たびに書き出します。
- 変換プログラムは `fork` と `exec` で切り離して起動する別のプロセスです。Apache を再読み込みしても止まらず、
  変換が失敗しても Apache には影響しません。systemd のもとで Apache を停止・再起動すると、Apache のほかのプロセスと
  一緒に終了します（ユニットの `KillMode=mixed`）。その場合も何も残りません（次の項目）。
- 変換が中断されても何も残りません（次世代版はアトミックに書き込みます）。次のリクエストで改めて変換します。
- 変換の設定（`policy`・`min_saving`・`extensions`・`icc`・`webp`・`avif`・上限。[リセットが必要な設定](../reference/configuration#リセットが必要な設定)
  を参照）を変えると、変換プログラムはキャッシュが別の設定で作られたことに気づき（`config.stale`）、次世代版を削除して、
  リクエストに応じて変換し直します。

## ディスクの空き

モジュールは、画像のリクエスト100件ごとに `cache_dir` のあるファイルシステムの空きを確かめます。`min_free`
（既定値 `1GB`、[サイズの書き方](../reference/configuration#サイズの書き方)）を下回ると変換プログラムを起動せず、
`disk.low` を1回記録します。オリジナルとすでにある次世代版は配信し続けます。空きが戻ると `disk.ok` を記録します。

## 消えたオリジナル

モジュールはオリジナルの削除を追いかけません。消えたオリジナルの次世代版と記録はディスクに残りますが、配信はされません。
モジュールはまずオリジナルを確かめるので、Apache は通常どおり 404 を返します。容量を空けたい場合は、ときどき
`imagenext-batch run` を実行してください（[imagenext-batch と組み合わせる](#imagenext-batch-と組み合わせる)）。

## imagenext-batch と組み合わせる

モジュールは単独で動きます。[imagenext-batch](../batch/) を一緒に導入すると、次のことができるようになります。

| コマンド | |
|---|---|
| `run` | アクセスの前にすべての画像を変換し、消えたオリジナルの次世代版を削除する |
| `status`・`explain` | 件数と削減量の表示、画像がなぜそう配信されるかの表示 |
| `check --web-user apache` | 設定と権限の確認 |
| `reset` | image/next が書いたものをすべて削除する |

モジュールがそのサイトのために書き出した `effective.toml` を指定すると、同じ設定とディレクトリを使います。ディレクトリを
所有する Apache のユーザーで実行してください。

```sh
sudo -u apache imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

モジュールのキャッシュのために別の `batch.toml` を書かないでください。既定値がモジュールとは異なります。

## 権限

キャッシュのディレクトリと状態のディレクトリ（`state_dir`）は Apache のユーザーが所有します（起動時にマスタープロセスが
root の権限で作り、このユーザーに渡します）。モジュールはそれを読み、変換プログラムが次世代版と記録を書き込みます。
Apache は自分のユーザーが書いたものを読むので、既定のモードを変える必要はありません。
[キャッシュの構成](../reference/cache-layout#権限) を参照してください。

## SELinux

RHEL 互換のシステムでは、パッケージが SELinux のポリシーモジュールを入れます。`/var/lib/imagenext` にラベルを付け、
Apache がそこへ書き込むことと、同梱の変換プログラムを起動することを許可します。`cache_dir` や `state_dir` をほかの場所に
移した場合は、そのディレクトリにラベルを付けてください。

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

`imagenext-batch check` は SELinux による拒否を原因の候補として示します。[インストール](../guide/install#selinux) を
参照してください。

## ログ

モジュールと変換プログラムは Apache のエラーログに書きます。記録のデータベースが壊れると、すべてのリクエストが
オリジナルの配信に戻り、`store.error` として1分に1回記録されます。`convert.failed`・`disk.low`・`store.error`・`state.mismatch` に注意して
ください。イベントは [ログ](../reference/logging) を参照してください。キャッシュと状態のディレクトリは作り直せるので、
バックアップの対象から外してください（[バックアップ](../operations/#バックアップ)）。

## 再読み込みと更新

再読み込みでディレクティブを読み直し、`effective.toml` を書き直します。設定の検査では先に設定を確かめます（知らない
ディレクティブ、誤った値、サーバーの設定とバーチャルホスト以外に書いたパスのディレクティブ）。

```sh
sudo apachectl configtest && sudo systemctl reload apache2   # Debian, Ubuntu (RHEL-compatible: httpd)
```

`configtest` は `.htaccess` を読みません。そこでの誤りは `500` とエラーログに現れます。

パッケージを更新すると、モジュールと変換プログラムが一緒に入れ替わります。変換プログラムは変換のたびに起動するので、
次の変換から新しい版になります。モジュールは、Apache が動いていて設定の検査に通れば、パッケージが Apache を
graceful に再読み込みして読み込み直します（処理中のリクエストは切れません）。検査に通らないときは再読み込みせず、
警告を表示します。FreeBSD では `pkg upgrade` のあとに `service apache24 graceful` を実行してください。
[更新とリセット](../operations/upgrades) を参照してください。

## 削除

**先に設定を外し、そのあとでパッケージを削除します。** パッケージを先に削除すると、設定に残った `ImageNext` の
ディレクティブのせいで、Apache は次の再起動で起動しなくなります（`Invalid command 'ImageNext'`）。パッケージを削除するときは、まだ指令を使っている
ファイルを挙げた警告が出ます。削除そのものは止まりません。

1. `ImageNext` のディレクティブを外し（または `ImageNext Off` にし）、再読み込みします: `sudo apachectl configtest && sudo
   systemctl reload apache2`（RHEL 互換では `httpd`。FreeBSD では `service apache24 graceful`）。
2. パッケージを削除します。
3. `cache_dir` と `state_dir`（`/var/lib/imagenext/<site>`）を削除します。ほかの形態がサイトを引き継ぐ場合（下記）は残します。

パッケージを削除しても壊れない設定にしておくには、ディレクティブを囲みます（警告にはそのファイルも挙がります）。

```apache
<IfModule imagenext_module>
    ImageNext On
</IfModule>
```

[削除](../guide/install#削除) を参照してください。

## Apache と nginx を乗り換える

キャッシュと記録はモジュールではなくサイト（ドキュメントルートから名付けた `/var/lib/imagenext/<site>/`）に属します。
このモジュールから nginx のモジュールへ（またはその逆へ）サイトを移しても、次世代版はすべてそのまま使われ、変換し直しは
起きません。

1. `ImageNext` のディレクティブを外し、Apache を再読み込みします。
2. nginx のモジュールを導入し、同じ `root` の `server` に `imagenext { }` ブロックを加えて、nginx を再読み込みします。
3. Apache を使わなくなったら、このパッケージを削除します。`/var/lib/imagenext/<site>` は残します。

両方のモジュールを同時に導入することもできます（nginx の裏の別のポートで Apache を動かす場合など）。1つのサイトでは、
どちらか一方のサーバーでだけ image/next を有効にしてください。

## トラブルシューティング

| 症状 | 原因 |
|---|---|
| いつもオリジナルが返り、エラーログに `store.error` があり、次世代版が書かれない | Apache のユーザーがキャッシュか状態のディレクトリに書き込めません。RHEL でディレクトリを移した場合は [SELinux](#selinux) のラベルを付けてください。 |
| いつもオリジナルが返り、エラーログに `disk.low` がある | 空きが `min_free` より少なくなっています（[ディスクの空き](#ディスクの空き)）。 |
| いつもオリジナルが返り、エラーログに `convert.spawn_failed` がある | 変換プログラムを起動できません。導入されていて実行できるか、SELinux（[ラベル](#selinux)）・AppArmor が Apache からの実行を許しているかを確かめてください。 |
| いつもオリジナルが返り、エラーはない | その場所で `ImageNext` が Off（既定）か、モジュールが扱わないリクエストです（[扱うリクエスト](./configuration#扱うリクエスト)）。 |
| エラーログに `MDB_READERS_FULL` がある | `records_max_readers`（`ImageNextRecordsMaxReaders`）が Apache のプロセスの数より少なく、足りない分はファイルだけで判断しています。値を上げてください。 |

ほかの症状は共通の [トラブルシューティング](../operations/troubleshooting) を参照してください。
