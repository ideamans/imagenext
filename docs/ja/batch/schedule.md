---
title: "cron とデプロイ"
description: "imagenext-batch をいつ、どう動かすか。デプロイのあと、cron、systemd のタイマー、タスク スケジューラ、時間を区切った実行です。"
---

# cron とデプロイ

Web サーバーは次世代版のファイルがある限りそれを配信するので、次世代版をオリジナルに合わせて保つのは一括変換の役目です。
**デプロイのたび** と **定期的に**（CMS からのアップロードのため）実行してください。

変換するものがない実行はファイルを `stat` するだけなので、頻繁に動かしても負担はわずかです。Linux では [systemd のタイマー](#systemd-timer)、FreeBSD とレンタルサーバーでは [cron](#cron) を使います。

サービスを動かせるマシンなら、[imagenext-watch](../watch/) が新しい画像を次の実行を待たずに数秒で変換します。cron も要りません。

## デプロイのあと

```sh
# デプロイのスクリプトの最後に（Web サーバーのユーザーで）
imagenext-batch run --quiet
```

### キャッシュを消すデプロイ

::: warning
`rsync --delete`・`git clean -fdx`・ドキュメントルートを丸ごと置き換えるデプロイは、一括変換が作ったものごと
`<root>/imagenext` を削除します。デプロイの対象から外すか、`cache_dir` をルートの外に移してください
（[nginx](../guide/serve-nginx)・[Apache](../guide/serve-apache)・[IIS](../guide/serve-iis)）。

```sh
rsync -a --delete --exclude=/imagenext/ build/ /var/www/html/
git clean -fdx -e imagenext            # .gitignore にも /imagenext/ を足す
```

消えてしまった場合は、次の `run` がすべてを変換し直すまでオリジナルを配信します。
:::

## systemd のタイマー {#systemd-timer}

Linux では systemd のタイマーで定期実行します。ほかに何も入れる必要がありません。**Debian 12 以降と Amazon Linux 2023
ではこちらを使ってください。** これらには cron のデーモンが入っておらず、`/etc/cron.d` に書いた行は実行されないうえ、
何も知らせてくれません。

root での最初の実行でディレクトリを作ったあとに設定します（[はじめかた](./get-started#convert)）。

```sh
sudo imagenext-batch gen systemd --out /etc/systemd/system   # imagenext-batch.service と .timer を書き出す
sudo systemctl daemon-reload
sudo systemctl enable --now imagenext-batch.timer
systemctl list-timers imagenext-batch.timer                   # 次に動く時刻
```

サービスは15分ごとに Web サーバーのユーザー（`www-data`。RHEL 互換では `apache`）で `imagenext-batch run --quiet` を実行
します。RHEL 互換で nginx だけで配信しているサイトには `apache` ユーザーがないので、最初の実行と同じく `gen systemd` に
`--user nginx` を付けてください。`root` を読めない・キャッシュに書けないユーザーは `gen systemd` が拒否します。生成する
サービスには `Nice=10` と `IOSchedulingClass=idle` が入っていて、出力はジャーナルに残ります（`journalctl -u imagenext-batch`）。
`--out` を付けない場合、`gen systemd` はサービスを、`gen systemd --timer` はタイマーを出力するので、自分で書き込めます。

## cron

systemd がない環境（FreeBSD）や、cron を使いたい場合です。**cron が入っていて動いている必要があります。** Debian 12 以降と
Amazon Linux 2023 には既定で入っていません。先に入れるか、[systemd のタイマー](#systemd-timer)を使ってください。

```sh
sudo apt install cron                                        # Debian
sudo dnf install cronie && sudo systemctl enable --now crond   # Amazon Linux 2023
```

root での最初の実行でディレクトリを作ったあと（[はじめかた](./get-started#convert)）、Web サーバーのユーザーで実行します
（[権限](./operations#権限)）。

::: code-group

```sh [Debian / Ubuntu]
# /etc/cron.d/imagenext
*/15 * * * * www-data nice -n 10 ionice -c3 /usr/bin/imagenext-batch run --quiet
```

```sh [RHEL 互換]
# /etc/cron.d/imagenext   （nginx のサイトでは apache の代わりに nginx）
*/15 * * * * apache nice -n 10 ionice -c3 /usr/bin/imagenext-batch run --quiet
```

```sh [FreeBSD]
# /etc/cron.d/imagenext   （FreeBSD には ionice がないので nice だけ）
*/15 * * * * www nice -n 10 /usr/local/bin/imagenext-batch run --quiet
```

```sh [コントロールパネル（レンタルサーバー）]
# ユーザーの crontab: ユーザーの列はなく、絶対パスで書く
*/15 * * * * /home/you/imagenext/imagenext-batch run --quiet --max-time 50s --config /home/you/imagenext/batch.toml
```

:::

`nice` と `ionice -c3`（I/O を idle に）で、長い実行がサイトを遅くしないようにします。実行は日時の変わったオリジナルだけを
変換するので、2回目からは短く済みます。大きなサイトの最初の実行は数時間かかることがあるので、空いている時間帯に始めるか
[区切って](#時間を区切った実行) 実行し、小さなサーバーでは `jobs = 1` のままにしてください。

cron のジョブが失敗しても、サイトには何も現れません。出力は crontab の持ち主へのメールになります。そのメールが届くように
してください（ファイルの先頭の `MAILTO=`、またはコントロールパネルのメールの宛先）。レンタルサーバーでは、バイナリに
`755` のパーミッションが必要です（[SSH が使えないレンタルサーバー](./get-started#shared-hosting-without-ssh)）。

cron では設定ファイルがなくても構いません。`--root` だけを指定すると既定の設定で動き、キャッシュは
`<root>/imagenext`、記録は `/var/lib/imagenext/<site>/state` になります（`--cache` と `--state` で変えられます）。Web サーバーの
設定も同じオプションで出力します（`imagenext-batch gen nginx --root /var/www/html`）。

```sh
*/15 * * * * www-data nice -n 10 ionice -c3 /usr/bin/imagenext-batch run --quiet --root /var/www/html
```

`/etc/cron.d` の代わりに、Web サーバーのユーザーの crontab（`sudo crontab -u www-data -e`。ユーザーの列なし）にも書けます。
cron とシェルでは umask が違いますが、一括変換が `file_mode` と `dir_mode` を自分で適用するので影響しません。

## Windows

管理者としてタスクを作り、ログオンしていなくても動くアカウントを指定します。`-User`（`schtasks` では `/RU`）がないと、
タスクは作成したユーザーがログオンしている間しか動かず、サーバーでは実質動きません。`SYSTEM` はキャッシュと状態の
ディレクトリに書き込めます。IIS のアプリケーションプールは読むだけです。

```powershell
$a = New-ScheduledTaskAction -Execute "$env:ProgramFiles\imagenext\imagenext-batch.exe" `
       -Argument 'run --quiet --config C:\ProgramData\imagenext\batch.toml'
$t = New-ScheduledTaskTrigger -Once -At (Get-Date) -RepetitionInterval (New-TimeSpan -Minutes 15)
Register-ScheduledTask -TaskName imagenext -Action $a -Trigger $t -User SYSTEM
Start-ScheduledTask imagenext; Get-ScheduledTaskInfo imagenext   # LastTaskResult が 0 なら成功
```

`schtasks` では `schtasks /Create /TN imagenext /SC MINUTE /MO 15 /RU SYSTEM /TR "…"` です。

## 時間を区切った実行

ジョブの実行時間に制限があるホスティングでは、早めに切り上げて次回に続けます。

```sh
imagenext-batch run --max-time 50s    # 終了コード 4：途中で切り上げた。続きがある
while imagenext-batch run --max-time 50s; [ $? -eq 4 ]; do :; done
```

途中で止められても失うものはありません。終わった変換は記録済みです。

## 同時に1つだけ

ある `run` が動いている間に別の `run` を起動すると、すぐに終了コード `3` で終わります。cron の実行が重なっても
問題ありません。
