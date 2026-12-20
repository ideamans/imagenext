---
title: "はじめかた"
description: "imagenext-batch を導入して設定し、サイトの画像を変換してから、Web サーバーごとのページに進みます。FTP と cron だけのレンタルサーバーでの手順も説明します。"
---

# はじめかた

FTP / SFTP とコントロールパネルだけで SSH が使えないレンタルサーバーでは、
[SSH が使えないレンタルサーバー](#shared-hosting-without-ssh) の手順に従ってください。PHP が動くサーバーなら、
[PHP 版](../php/) のほうがさらに簡単です。同じことをブラウザの画面から行えます。

## 1. 導入

お使いのシステムに `imagenext-batch` をインストールします（[インストール](./install)）。たとえば Debian・Ubuntu では、
そのページの手順でリポジトリを一度追加してから、次を実行します。

```sh
sudo apt install imagenext-batch
```

## 2. 設定 {#configure}

設定ファイルを書きます（別のファイルは `--config <path>` で指定します）。

::: code-group

```toml [Linux: /etc/imagenext/batch.toml]
root = "/var/www/html"
policy = "webp"
```

```toml [FreeBSD: /usr/local/etc/imagenext/batch.toml]
# batch.toml.sample をコピーします。apache24 のドキュメントルートが設定済みです
root = "/usr/local/www/apache24/data"
policy = "webp"
```

```toml [Windows: %ProgramData%\imagenext\batch.toml]
root = 'C:\inetpub\wwwroot'
policy = "webp"
```

:::

次世代版は `<root>/imagenext`（`cache_dir`）に置かれます。どの Web サーバーも、通常のファイルの扱いで配信できます。
記録とロックは `state_dir` に置かれます。既定は `/var/lib/imagenext/<site>/state`（例: `/var/lib/imagenext/var-www-html/state`）で、
ドキュメントルートの外です（[ほかの OS](../reference/configuration#per-operating-system)）。すべての項目は
[設定](../reference/configuration) を参照してください。

`check` は設定ファイルを検証し、実行したユーザーが何を書き込めて何を書き込めないかを表示します。何も変更しません。

```sh
sudo -u www-data imagenext-batch check          # Debian / Ubuntu
sudo -u apache imagenext-batch check            # RHEL 互換（nginx なら -u nginx）
su -m www -c 'imagenext-batch check'            # FreeBSD
```

まだ無いディレクトリは、root での最初の実行（手順 3）で作られるものとして表示されます。

## 3. 変換 {#convert}

**最初の1回は root で**実行します（Windows では管理者として）。最初の実行が `cache_dir` とサイトの状態のディレクトリを作り、
Web サーバーのユーザー（`www-data`。RHEL 互換では `apache`、FreeBSD では `www`。ほかのユーザーは `--user nginx` のように指定）に
渡します。これで、以後のタイマーや cron からの実行がそのユーザーで動きます。

```sh
sudo imagenext-batch run            # FreeBSD: root で imagenext-batch run
```

```text
converted 1,204 originals in 3m12s
  adopted 1,151   rejected 49   unsupported 0   failed 4
  412.6 MB → 118.3 MB (-71.3 %)
```

以後は Web サーバーのユーザーで実行します（[変換するユーザー](../reference/configuration#service-user)）。書き込むファイル
（umask にかかわらず `0644`、ディレクトリは `0755`）を、Web サーバーはそのまま読めます。`group` と `file_mode` が要るのは、
デプロイ用のユーザーなど、ほかのユーザーも実行する場合だけです（[権限](./operations#権限)）。

最初の実行はサイト全体を変換するので、大きなサイトでは数時間かかることがあります。小さなサーバーでは `jobs = 1` のままにし、
低い優先度で動かすか（Linux では `nice -n 10 ionice -c3`、FreeBSD では `nice -n 10`）、区切って変換してください。区切るには
`imagenext-batch run --max-time 10m` を、終了コードが `4` でなくなるまで繰り返します。2回目からは変わったものだけを
変換します。

## 4. 配信

Web サーバーに合わせて設定を生成します。

- [nginx](../guide/serve-nginx): `imagenext-batch gen nginx`
- [Apache（.htaccess）](../guide/serve-apache): `imagenext-batch gen htaccess`
- [IIS](../guide/serve-iis): `imagenext-batch gen iis`

## 5. 鮮度を保つ

デプロイのたびと定期的に一括変換を実行します（[cron とデプロイ](./schedule)）。Linux では systemd のタイマーが15分ごとに
Web サーバーのユーザーで実行します（RHEL 互換で nginx だけのサイトは `gen systemd` に `--user nginx`）。FreeBSD では
[cron](./schedule#cron) を使います。

```sh
sudo imagenext-batch gen systemd --out /etc/systemd/system
sudo systemctl daemon-reload
sudo systemctl enable --now imagenext-batch.timer
```

Debian 12 以降と Amazon Linux 2023 には cron のデーモンがなく、`/etc/cron.d` に書いた行は実行されません。cron がない場合は
[CGI と Web cron](./cgi) を参照してください。サービスを動かせるなら、同じ Web サーバーの規則のまま
[imagenext-watch](../watch/) が新しい画像を数秒で変換します。

::: warning キャッシュを消すデプロイ
`rsync --delete`・`git clean -fdx`・ドキュメントルートを丸ごと置き換えるデプロイは、`<root>/imagenext` を削除します。
デプロイの対象から外す（`--exclude=/imagenext/`、`git clean -e imagenext`）か、`cache_dir` をルートの外に移してください
（[詳細](./schedule#キャッシュを消すデプロイ)）。
:::

## SSH が使えないレンタルサーバー {#shared-hosting-without-ssh}

FTP / SFTP とコントロールパネルの cron しか使えない場合は、コマンドが要る作業を手元のパソコンで行い、残りを cron に任せます。
ファイルは手元で作ってからアップロードします。

1. **ダウンロード**: `https://pkg.imagenext.net/download/imagenext-batch/latest/` からサーバー用のアーカイブを取得し、手元で
   展開します。ほとんどのレンタルサーバー（x86_64 の Linux）は `linux_amd64`、FreeBSD のサーバーは `freebsd_amd64` です。
2. **`batch.toml` を書く**: `root` にはコントロールパネルに表示されるドキュメントルートの絶対パスを書きます。結果を確かめる
   場所が分かるよう、`state_dir` も指定します。

   ```toml
   root = "/home/you/public_html"
   state_dir = "/home/you/imagenext/state"
   policy = "webp"
   ```

3. **アップロード**: `imagenext-batch` と `batch.toml` を、ドキュメントルートの外の `/home/you/imagenext/` にバイナリモードで
   アップロードします。続けて、FTP クライアントの「属性の変更」（パーミッションの変更）で `imagenext-batch` を **755** にします。
   多くの FTP クライアントは実行権限を落とします。そのままでは cron が毎回失敗し、サイトの見た目には何も現れません。
4. **規則を手元で生成する**: 手元のパソコン用（Windows・macOS・Linux）のアーカイブも取得し、
   `imagenext-batch gen htaccess --config batch.toml > htaccess.txt` を実行します。規則にはパスが含まれないので、サーバーで
   生成するものと同じです。`public_html/.htaccess` の先頭に貼り付けます（[Apache（.htaccess）](../guide/serve-apache)）。
5. **cron の行を加える**: コントロールパネルで登録します。ユーザーの列はなく、絶対パスが必要です。

   ```sh
   */15 * * * * /home/you/imagenext/imagenext-batch run --quiet --max-time 50s --config /home/you/imagenext/batch.toml
   ```

   自分のユーザーのまま実行します。レンタルサーバーでは Web サーバーが自分のユーザーとして、または読み取り権限でファイルを
   読むので、切り替える先の Web サーバーのユーザーはありません。

最初の実行を待たずに確かめるには、1回動くまで行を `* * * * *` にし、そのあと `*/15` に戻します。FTP で次を確かめます。

- `public_html/imagenext/` があり、画像のパスに対応する `.webp` ファイルが入っている
- `/home/you/imagenext/state/last-run.json` に、前回の実行の時刻と件数がある
- サイトの画像が、ブラウザの開発者ツール（ネットワーク）で `Content-Type: image/webp` になっている

何もできていなければ、`check` の結果を cron に書かせます。
`* * * * * /home/you/imagenext/imagenext-batch check --config /home/you/imagenext/batch.toml > /home/you/imagenext/check.txt 2>&1`
の行を加え、1分後に `check.txt` を取得して、行を削除します。失敗した実行の通知が届くよう、コントロールパネルで cron の
メールの宛先を自分のアドレスにしてください。
