---
title: "システムに変更を加えるコマンド"
description: "service install・service uninstall・reset は、変更内容を示して確認を取り、すべての手順を実行できることを検査してから変更します。"
---

# システムに変更を加えるコマンド

::: warning 予定
まだリリースしていません。要件を固めるため、予定している動作を記載しています。
:::

画像の変換ではなく、マシンの側に変更を加えるコマンドがあります。サービスの登録や削除、キャッシュを空にする操作です。
途中までしか変更されない状態を作らないよう、これらはすべて同じ流れで動きます。

| コマンド | 変更するもの |
|---|---|
| `imagenext-watch service install` / `uninstall` | `imagenext-watch` サービスと、サイトのディレクトリ（Linux では `/var/lib/imagenext/<site>`）（[運用](../watch/operations#サービス)） |
| `imagenext-server service install` / `uninstall` | `imagenext-server` サービスと、サイトのディレクトリ（[運用](../server/operations#サービスとして登録する)） |
| `imagenext-batch reset` | 次世代版・印・記録の削除（[リセット](../operations/upgrades#リセット)） |

`service install` は、アーカイブで入れた場合と Windows のためのものです。Linux と FreeBSD の `imagenext-watch`・
`imagenext-server` のパッケージは、サービス（systemd のユニットか rc.d のスクリプト。無効の状態）をすでに入れています。
パッケージで入れたなら、登録ではなく有効にします（`systemctl enable --now`、`sysrc …_enable=YES`）。パッケージがなければ、
`service install` が同じユニットや rc.d のスクリプトを書き込みます（rc.d のスクリプトは `sysrc` で有効にもします）。
Windows では Windows サービスを登録します。macOS にはサービスはなく、プログラムはフォアグラウンドで実行します。
OS ごとのパスと名前は [OS ごとの場所](./configuration#per-operating-system)を参照してください。以下の例は Linux で
アーカイブから入れた場合のものです。

出力するだけのコマンド（`gen`・`check`・`status`・`explain`）と、変換そのもの（`imagenext-batch run`・`convert`、コマンドなしの `imagenext-watch`）は確認を求めません。

## 3つの段階

1. **変更内容を示す。** これから行う変更をすべて表示します。書き込む・削除するファイルとそのパス、作成するユーザー、
   登録・停止・削除するサービスです。行わないこと（サービスの起動など）も示します。この時点では何も変わっていません。
2. **確認する。** `Proceed? [y/N]` と尋ねます。`y` か `yes` 以外の答えでは、何も変更せずに終わります。
3. **検査してから実行する。** 最初の変更の前に、すべての手順を実際に実行できるかを検査します。1つでも失敗すれば、
   失敗した項目をすべて対処方法と一緒に表示し、**何も変更しません**。すべて合格したときだけ、示した順に変更します。

```text
$ sudo imagenext-watch service install --config /etc/imagenext/watch.toml
This will:
  1. create /var/lib/imagenext/var-www-html owned by www-data
  2. write /etc/systemd/system/imagenext-watch.service (new)
       User=www-data
       ExecStart=/usr/local/bin/imagenext-watch --config /etc/imagenext/watch.toml
  3. run systemctl daemon-reload
It will not enable or start the service.
Proceed? [y/N] y
Checking:
  ok    running as root
  ok    systemd is running
  ok    /etc/imagenext/watch.toml is valid
  ok    www-data can read /usr/local/bin/imagenext-watch and /etc/imagenext/watch.toml
  ok    www-data can read /var/www/html
  ok    www-data can write /var/www/html/imagenext
  ok    /var/lib/imagenext/var-www-html can be created (or is already owned by www-data)
  ok    no other unit is named imagenext-watch.service
Done. Start it with: sudo systemctl enable --now imagenext-watch
```

```text
Checking:
  ok    running as root
  ok    systemd is running
  ok    /etc/imagenext/watch.toml is valid
  FAIL  www-data cannot write /var/www/html/imagenext
        sudo chown -R www-data: /var/www/html/imagenext
Nothing was changed.
```

検査に合格したあとで手順が失敗した場合（その瞬間にディスクが一杯になった、など）は、それまでに行った変更を元に戻し、
エラーを表示して終了コード `1` で終わります。

## 検査する項目

| コマンド | 検査 |
|---|---|
| `service install`（Linux・FreeBSD） | root で実行していること。サービス管理が使えること（Linux は systemd が init であること、FreeBSD は rc.d）。設定ファイル（`watch.toml`・`server.toml`）が正しいこと。サービスのユーザー（[Web サーバーのユーザー](./configuration#service-user)、または `--user`）が存在すること。そのユーザーがプログラム・設定ファイル・ルートを読めて、キャッシュと状態のディレクトリに書けること（サイトのディレクトリをそのユーザーのために作れるか、すでにそのユーザーのものであること）。image/next が書いたもの以外に、同じ名前のユニット・rc.d のスクリプトがないこと |
| `service install`（Windows） | 管理者として実行していること。サービス マネージャーに接続できること。設定ファイルが正しいこと。`LocalService` がプログラム・設定ファイル・ルートを読めて、キャッシュと状態のディレクトリに書けること。image/next が登録したもの以外に、同じ名前のサービスがないこと |
| `service uninstall` | root・管理者として実行していること。ユニット・rc.d のスクリプト・サービスのいずれかが存在し、`service install` が書いた・登録したものであること（パッケージが入れたものはパッケージと一緒に削除します） |
| `reset` | 状態のディレクトリが image/next のもの（`settings` がある）で、キャッシュと状態のディレクトリに書き込めること。`run` や `imagenext-watch` がロックを持っていないこと |

image/next がすでに同じ内容で書いたユニット・サービスがあれば、`service install` は「変更なし」と表示して終了コード `0` で終わります。
内容が違えば、変更内容に**置き換え**として、変わる行と一緒に示します。パッケージがすでにサービスを入れていれば、
`service install` はそのことを表示し、何も変更せずに終了コード `0` で終わります。動いているサービスを `service uninstall` するときは、
停止を最初の手順として示します。

`run` や `imagenext-watch` がロックを持っているときの `reset` は、これまでどおり変更の前に終了コード `3` で終わります。

## 端末がないとき

| オプション | |
|---|---|
| `--yes` | 確認を省きます。変更内容の表示と検査は行います。スクリプトや構成管理から使うときに指定します。 |
| `--dry-run` | 変更内容を表示して検査だけを行い、何も変更しません。すべて合格なら終了コード `0`、それ以外は `5` です。 |

`--yes` がなく、入力が端末でないときは、変更内容を表示して止まります。来ない答えを待ち続けることはありません。
`--json` を付けると、変更内容と検査の結果を JSON で出力します。

## 終了コード

| コード | 意味 |
|---|---|
| `0` | 完了、または変更なし。 |
| `1` | 検査に合格したあとで手順が失敗しました。行った変更は元に戻しています。 |
| `5` | **何も変更していません**。答えが `y` でなかった、端末がなく `--yes` もなかった、または検査に失敗しました。 |
