---
title: "運用"
description: "ngx_imagenext の運用：同梱の変換プログラム、ディスクの空き、権限、SELinux、ログ、再読み込み、更新、削除、トラブルシューティングです。"
---

# 運用

## 変換

- モジュールはオリジナルを返したあと、同梱の変換プログラム（`/usr/libexec/imagenext/nginx/imagenext-convert`）を
  その画像のために起動します。変換プログラムは低い優先度（`nice 10`）で変換して終了します。同時に動くのは最大
  `jobs` 件で、同じ画像を同時に二重に変換することは通常ありません（[ロック](../reference/cache-layout#ロック)）。空きがなければ起動せず、その画像への
  あとのリクエストで改めて変換します。変換プログラムが異常終了して残った枠は、5分間更新されなければ、またはそのプロセスが
  もう存在しなければすぐに、引き継ぎます。
- 画像の内容を変えずに書き直す**デプロイのあと**（チェックアウト、`rsync -a`）は、そのうち1枚への最初のリクエストで、空きが
  なくても変換プログラムを起動します。変換プログラムはその画像と、デプロイが書き直したほかのすべての画像の時刻を、変換せず、
  枠も使わずに1回で合わせます（ログに `restamp.sweep`。[デプロイ](../reference/records#deploys)）。数秒でサイト全体が元どおりに
  配信されます。
- 変換プログラムはサーバーの設定を `<state_dir>/effective.toml` から読みます。このファイルはモジュールが、設定が変わったときは変換プログラムを起動する前にも、起動時と再読み込みの
  たびに書き出します。
- 変換プログラムは `fork` と `exec` で切り離して起動する別のプロセスです。nginx を再起動・再読み込みしても止まらず、
  変換が失敗しても nginx には影響しません。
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
モジュールはまずオリジナルを確かめるので、nginx は通常どおり 404 を返します。容量を空けたい場合は、ときどき
`imagenext-batch run` を実行してください（[imagenext-batch と組み合わせる](#imagenext-batch-と組み合わせる)）。

## imagenext-batch と組み合わせる

モジュールは単独で動きます。[imagenext-batch](../batch/) を一緒に導入すると、次のことができるようになります。

| コマンド | |
|---|---|
| `run` | アクセスの前にすべての画像を変換し、消えたオリジナルの次世代版を削除する |
| `status`・`explain` | 件数と削減量の表示、画像がなぜそう配信されるかの表示 |
| `check --web-user nginx` | 設定と権限の確認 |
| `reset` | image/next が書いたものをすべて削除する |

モジュールがそのサーバーのために書き出した `effective.toml` を指定すると、同じ設定とディレクトリを使います。ディレクトリを
所有する nginx のユーザーで実行してください。

```sh
sudo -u nginx imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

モジュールのキャッシュのために別の `batch.toml` を書かないでください。既定値がモジュールとは異なります。

## 権限

キャッシュのディレクトリと状態のディレクトリ（`state_dir`）は nginx のユーザーが所有します（起動時にマスタープロセスが
root の権限で作り、このユーザーに渡します）。モジュールはそれを読み、変換プログラムが次世代版と記録を書き込みます。
nginx は自分のユーザーが書いたものを読むので、既定のモードを変える必要はありません。
[キャッシュの構成](../reference/cache-layout#権限) を参照してください。

## SELinux

RHEL 互換のシステムでは、パッケージが SELinux のポリシーモジュールを入れます。`/var/lib/imagenext` にラベルを付け、
nginx がそこへ書き込むことと、同梱の変換プログラムを起動することを許可します。`cache_dir` や `state_dir` をほかの場所に
移した場合は、そのディレクトリにラベルを付けてください。

```sh
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

`imagenext-batch check` は SELinux による拒否を原因の候補として示します。[インストール](../guide/install#selinux) を
参照してください。

## ログ

モジュールと変換プログラムは nginx のエラーログに書きます。モジュールの行は nginx を通るため、`error_log` の
レベル以上のものだけが残ります。ディストリビューションの既定（`error`）では `disk.low` などの警告が出ないので、
`error_log /var/log/nginx/error.log warn;` にしてください。記録のデータベースが壊れると、すべてのリクエストが
オリジナルの配信に戻り、`store.error` として1分に1回記録されます。`convert.failed`・`disk.low`・`store.error`・`state.mismatch` に注意して
ください。イベントは [ログ](../reference/logging) を参照してください。キャッシュと状態のディレクトリは作り直せるので、
バックアップの対象から外してください（[バックアップ](../operations/#バックアップ)）。

## 再読み込みと更新

再読み込みで `imagenext` ブロックを読み直し、`effective.toml` を書き直します。設定の検査では先に設定を確かめます（知らない
設定、誤った値、書けない場所に置いたブロック、`root` の不足）。

```sh
sudo nginx -t && sudo systemctl reload nginx
```

パッケージを更新すると、モジュールと変換プログラムが一緒に入れ替わります。変換プログラムは変換のたびに起動するので、
次の変換から新しい版になります。nginx は `nginx -s reload`（`systemctl reload nginx`）では最初に読み込んだモジュールを
使い続けるため、nginx が動いていて `nginx -t` に通れば、パッケージが nginx のオンラインアップグレード（新しい
マスタープロセスを起動して古いものを終了する。接続は切れません。Debian・Ubuntu では `invoke-rc.d nginx upgrade`、
RHEL 互換では `nginx-upgrade`）を行って読み込み直します。失敗したときは再起動します。`nginx -t` に通らないときは
何もせず、警告を表示します。手で読み込み直すときも、再読み込みではなくこのアップグレードか再起動を使ってください。
[更新とリセット](../operations/upgrades) を参照してください。

モジュールは1つの nginx の版に合わせて作っています。モジュールがまだ対応していない nginx をディストリビューションが出したとき:

- `apt upgrade` / `dnf upgrade` は、対応するモジュールが公開されるまで **nginx を保留します**（kept back）。公開を待ってください。
- `apt full-upgrade`・`apt install nginx`・リリースのアップグレードは、代わりにモジュールの**削除**を提案することがあります
  （`The following packages will be REMOVED: libnginx-mod-http-imagenext`）。進めないでください。設定に残った `imagenext { }`
  ブロックのせいで、nginx は次の再起動で失敗します（`unknown directive "imagenext"`）。

## 削除

**先に設定を外し、そのあとでパッケージを削除します。** nginx には知らないディレクティブを読み飛ばす方法がありません。
パッケージを先に削除すると、残った `imagenext { }` ブロックのせいで次の再起動やリブートが失敗し、サイト全体が止まります
（`unknown directive "imagenext"`）。パッケージを削除するとき（モジュールを削除する `apt full-upgrade` を含む）は、まだ指令を
使っているファイルを挙げた警告が出ます。削除そのものは止まりません。

1. `imagenext { }` ブロックを外し、再読み込みします: `sudo nginx -t && sudo systemctl reload nginx`。
2. パッケージを削除します（`sudo apt remove libnginx-mod-http-imagenext` / `sudo dnf remove nginx-module-imagenext`）。
3. `cache_dir` と `state_dir`（`/var/lib/imagenext/<site>`）を削除します。ほかの形態がサイトを引き継ぐ場合（下記）は残します。

[削除](../guide/install#削除) を参照してください。

## Apache と nginx を乗り換える

キャッシュと記録はモジュールではなくサイト（ドキュメントルートから名付けた `/var/lib/imagenext/<site>/`）に属します。
Apache のモジュールからこのモジュールへ（またはその逆へ）サイトを移しても、次世代版はすべてそのまま使われ、変換し直しは
起きません。

1. Apache のモジュールの設定（`ImageNext On`）を外し、Apache を再読み込みします。
2. このモジュールを導入し、同じ `root` の `server` に `imagenext { }` ブロックを加えて、nginx を再読み込みします。
3. Apache を使わなくなったら、Apache のモジュールのパッケージを削除します。`/var/lib/imagenext/<site>` は残します。

両方のモジュールを同時に導入することもできます（nginx の裏の別のポートで Apache を動かす場合など）。1つのサイトでは、
どちらか一方のサーバーでだけ image/next を有効にしてください。

## トラブルシューティング

| 症状 | 原因 |
|---|---|
| いつもオリジナルが返り、エラーログに `store.error` があり、次世代版が書かれない | nginx のユーザーがキャッシュか状態のディレクトリに書き込めません。RHEL でディレクトリを移した場合は [SELinux](#selinux) のラベルを付けてください。 |
| いつもオリジナルが返り、エラーログに `disk.low` がある | 空きが `min_free` より少なくなっています（[ディスクの空き](#ディスクの空き)）。 |
| いつもオリジナルが返り、エラーログに `convert.spawn_failed` がある | 変換プログラムを起動できません。導入されていて実行できるか、SELinux（[ラベル](#selinux)）・AppArmor が nginx からの実行を許しているかを確かめてください。 |
| いつもオリジナルが返り、エラーはない | サーバーに `imagenext { }` ブロックがないか、その location に `imagenext off;` があるか、モジュールが扱わないリクエストです（[扱うリクエスト](./configuration#扱うリクエスト)）。 |
| エラーログに `MDB_READERS_FULL` がある | `records_max_readers` が nginx のプロセスの数より少なく、足りない分はファイルだけで判断しています。値を上げてください。 |

ほかの症状は共通の [トラブルシューティング](../operations/troubleshooting) を参照してください。
