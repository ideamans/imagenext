---
title: "設定"
description: "image/next のすべての設定と、形態ごとの書き方（TOML・Apache のディレクティブ・nginx のブロック・PHP の配列）と既定値です。"
---

# 設定

どの形態も、同じ名前・同じ値の設定を理解します。書き方はそれぞれの環境の設定の書き方に合わせ、既定値とファイルは
形態ごとに持ちます。

| 形態 | 設定を書く場所 | 書き方 |
|---|---|---|
| [監視サービス](../watch/) | `/etc/imagenext/watch.toml` | TOML |
| [バッチ処理](../batch/) | `/etc/imagenext/batch.toml` | TOML |
| [Web サーバー](../server/) | `/etc/imagenext/server.toml` | TOML |
| [PHP](../php/) | `imagenext/config.php` | PHP の配列 |
| [Apache モジュール](../apache-module/) | サーバー全体・バーチャルホスト・`.htaccess` | `ImageNext…` のディレクティブ |
| [nginx モジュール](../nginx-module/) | `server` ブロック | `imagenext { }` のブロック |

ある形態のために書いたファイルを、ほかの形態に使い回すことはできません。次世代版と状態の置き場所や、ルートの決まり方など、
既定値が違うためです。値は写して使い、ファイルは形態ごとに用意してください。未知の設定はどの形態でもエラーにするので、
書き間違いを見逃しません。

## 形態ごとの書き方

1つの規則で、設定をそれぞれの書き方に対応づけます。ほとんどの設定はそのままのキーです。`webp`・`avif`・`log`
だけは、単独では意味の分かりにくいキーをまとめるグループです。

| 設定 | TOML | Apache | nginx | PHP |
|---|---|---|---|---|
| `policy` | `policy = "webp"` | `ImageNextPolicy webp` | `policy webp;` | `'policy' => 'webp',` |
| `exclude` | `exclude = ["raw/**", "tmp/**"]` | `ImageNextExclude raw/** tmp/**` | `exclude raw/** tmp/**;` | `'exclude' => ['raw/**', 'tmp/**'],` |
| `short_cache` | `short_cache = "5s"` | `ImageNextShortCache 5s` | `short_cache 5s;` | `'short_cache' => '5s',` |
| `webp` → `quality` | `[webp]`<br>`quality = 80` | `ImageNextWebpQuality 80` | `webp { quality 80; }` | `'webp' => ['quality' => 80],` |
| `file_mode` | `file_mode = "0640"` | `ImageNextFileMode 0640` | `file_mode 0640;` | `'file_mode' => '0640',` |
| `min_free` | `min_free = "1GB"` | `ImageNextMinFree 1GB` | `min_free 1GB;` | `'min_free' => '1GB',` |

- **Apache**：`ImageNext` の後に、設定の単語を大文字で区切ってつなげます（`cache_dir` → `ImageNextCacheDir`、
  `webp` → `quality` → `ImageNextWebpQuality`）。ディレクティブの名前は大文字と小文字を区別しません。
- **nginx**：`imagenext { }` の中にキーをそのまま書きます。グループは入れ子のブロックにします。
- **値**はどこでも同じです。`5s` のような[時間](#時間の書き方)、`1GB` のような[サイズ](#サイズの書き方)、下の表にある
  選択肢を書きます。リストは、Apache と nginx では空白で区切ります。モードは、TOML と PHP では8進数の文字列（`"0640"`）で
  書きます。

## パス

| キー | 既定値 | |
|---|---|---|
| `root` | [形態ごと](#形態ごとの既定値) | オリジナルのあるドキュメントルート。 |
| `cache_dir` | 形態ごと | 次世代版と印。Web サーバーが配信してよいのはこのディレクトリのファイルだけです。`root` そのものや、その親にはできません。ローカルのファイルシステムに置きます。 |
| `state_dir` | 形態ごと | 配信しないものすべて。変換の設定、記録、ロック、PHP のログ、`effective.toml` です。ドキュメントルートの外に置いてください。 |

`cache_dir` と `state_dir` が `root` の中にあっても、変換や削除の対象にはしません。Apache では、パスの設定はサーバー全体と
バーチャルホストの設定にだけ書けます。`.htaccess` には書けません。

## 権限

image/next が書き込むファイルとディレクトリの所有者は、変換を実行するユーザーです。既定では
[Web サーバーのユーザー](#service-user)なので、書き込んだものをそのまま読めます。次のキーが要るのは、ほかのユーザーが
変換する場合だけです（たとえばデプロイ用のユーザーが `imagenext-batch` を実行する場合）。グループとモードを決めます。

| キー | 既定値 | |
|---|---|---|
| `group` | なし（引き継ぐ） | 書き込むもののグループ。変換するユーザーが属するグループを指定します。指定しなければ、親ディレクトリに setgid ビットがあればそのグループ、なければユーザーのプライマリグループです。 |
| `file_mode` | `"0644"` | `cache_dir` の次世代版と印。 |
| `dir_mode` | `"0755"` | `cache_dir` に作るディレクトリ。`group` を指定したときは setgid ビットを加えます。 |

- モードとグループは、一時ファイルを所定の名前に変える前に設定します。そのため結果は umask（cron・systemd・シェルで
  それぞれ異なる）に左右されません。
- `state_dir` は `file_mode` と `dir_mode` を使わず、常に所有者とグループだけが読み書きできるようにします（ファイルは
  `0660`、ディレクトリは `2770`、グループは同じ `group`）。1つのサイトの状態は、別のユーザーが動かすこともある複数の
  パッケージで共有するためです。
- `check --web-user www-data` で、この設定で Web サーバーが次世代版を読めるかを確かめます。ユーザーが属していない
  `group` や、Web サーバーが読めない `file_mode` はエラーにします。
- 変更したあとは、次の `run` または棚卸しで、モードやグループの異なる既存のファイルを直します。
- Apache では、サーバー全体とバーチャルホストの設定にだけ書けます（`ImageNextGroup`・`ImageNextFileMode`・
  `ImageNextDirMode`）。
- Windows では使いません（ファイルはディレクトリの ACL を引き継ぎます）。`check` がそのことを表示します。

例：ほかのユーザーが変換し、Web サーバーがグループの権限だけで読む場合

```toml
group = "www-data"
file_mode = "0640"
dir_mode = "0750"
```

形態ごとに誰がどの権限を要るかは[キャッシュの構成](./cache-layout#権限)を参照してください。

## 形態ごとの既定値

ディレクトリは、パッケージではなく**サイト**ごとに持ちます。`<site>` は、ルートのパスの区切りを `-` に置き換えたものです
（`/var/www/html` → `var-www-html`。プロキシのモードではオリジンのホスト名）。同じサイトを扱うパッケージは、既定で同じ状態の
ディレクトリ（Linux では `/var/lib/imagenext/<site>/state`）を使い、ロック・記録・設定を共有します。そのため、`imagenext-watch` や別の
`run` が作業している間の `imagenext-batch run` は、待たずに終了コード `3` で終わります。
ほかの場所にするには `cache_dir` と `state_dir` を指定します。表は Linux のパスです。ほかの OS では、`/var/lib/imagenext` を
[その OS のサイトのディレクトリ](#per-operating-system)に読み替えてください。

| 形態 | `root` | `cache_dir` | `state_dir` |
|---|---|---|---|
| 監視サービス | 必須 | `<root>/imagenext`（次世代版を Web サーバーが配信するため） | `/var/lib/imagenext/<site>/state` |
| バッチ処理 | 必須（または `--root`） | `<root>/imagenext`（次世代版を Web サーバーが配信するため） | `/var/lib/imagenext/<site>/state` |
| Web サーバー（ローカルのモード） | 必須 | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |
| Web サーバー（プロキシのモード） | `/var/lib/imagenext/<site>/originals`（`<site>` はオリジンのホスト名） | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |
| PHP | `imagenext/` の1つ上のディレクトリ | `imagenext/cache`（`'serve' => 'direct'` で次世代版を Apache が配信するため） | `imagenext/.state`（`imagenext/.htaccess` で拒否する） |
| Apache モジュール | バーチャルホストの `DocumentRoot` | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |
| nginx モジュール | `server` の `root` | `/var/lib/imagenext/<site>/cache` | `/var/lib/imagenext/<site>/state` |

- サイトのディレクトリを置く場所（Linux では `/var/lib/imagenext`）はパッケージが作ります（所有者は root）。サイトのディレクトリは、最初に必要になったときに root の権限で
  作り、変換するユーザー（[Web サーバーのユーザー](#service-user)）に渡します。作るのは、モジュール（起動時）、
  imagenext-watch と imagenext-server のユニットや rc.d のスクリプト（プログラムの起動の前）、`service install`、
  root で実行した `imagenext-batch` です。
- それを作れないユーザーが `imagenext-batch` を実行したときは、代わりに `~/.local/state/imagenext/<site>/state` を使います。
  どちらを使っているかは `check` で表示します。
- `<state_dir>/settings` には、その状態のディレクトリがどのキャッシュのディレクトリのものかを記録します。`cache_dir` の違う
  パッケージは、その状態のディレクトリを使わずに止まります（終了コード `2`、ログのイベント `state.mismatch`）。2つのキャッシュの
  記録が混ざるのを防ぐためです。`cache_dir` をそろえるか、もう一方のパッケージの `effective.toml` を使ってください。
- ドキュメントルートに何かを置くのは監視サービス・バッチ処理・PHP だけです。そこでは Web サーバー自身が次世代版を配信するためです。

### OS ごとの場所 {#per-operating-system}

このマニュアルのパスは Linux のものです。ほかの OS では次のように読み替えてください。

| | Linux | FreeBSD | macOS（Homebrew。テスト用） | Windows |
|---|---|---|---|---|
| プログラム | `/usr/bin` | `/usr/local/bin` | `$(brew --prefix)/bin`（`/opt/homebrew/bin`） | `%ProgramFiles%\imagenext` |
| モジュールが同梱する変換プログラム | `/usr/libexec/imagenext` | `/usr/local/libexec/imagenext` | — | — |
| 設定（`watch.toml`・`batch.toml`・`server.toml`） | `/etc/imagenext` | `/usr/local/etc/imagenext`（パッケージは `watch.toml.sample` と `server.toml.sample` を置く。`.toml` にコピーして使う） | `$(brew --prefix)/etc/imagenext` | `%ProgramData%\imagenext` |
| サイトのディレクトリ（`<site>/state`、Web サーバーとモジュールの `<site>/cache`） | `/var/lib/imagenext` | `/var/db/imagenext` | `$(brew --prefix)/var/imagenext` | `%ProgramData%\imagenext` |
| 監視サービス・バッチ処理・Web サーバーを実行する[ユーザー](#service-user) | Web サーバーのユーザー。`www-data`（Debian・Ubuntu）、`apache`（RHEL 互換） | `www` | 実行した利用者 | `LocalService` |
| 監視サービスと Web サーバーのサービス | systemd のユニット `imagenext-watch.service`・`imagenext-server.service`。パッケージが無効の状態で入れる | rc.d のスクリプト `/usr/local/etc/rc.d/imagenext_watch`・`imagenext_server`。パッケージが無効の状態で入れる | なし。フォアグラウンドで実行する | Windows サービス。`service install` で登録する |
| 監視サービスと Web サーバーのログ | journald | `/var/log/imagenext-watch.log`・`/var/log/imagenext-server.log`。`newsyslog` でローテーションする | 端末（標準エラー出力） | 設定した `file`（[ログ](./logging)） |

macOS は開発とテストのためのものです。Homebrew の tap でプログラムを入れて手元で試せますが、サービスもモジュールもなく、
本番環境はサポートしません（[サポート方針](../project/support)）。

`imagenext-batch` には、どの OS にもサービスはありません。cron、デプロイのフック、タスクスケジューラーから実行します。

`service install` / `service uninstall` は、パッケージがサービスを入れない場合のためのものです。Linux と FreeBSD の
アーカイブやインストールスクリプトで入れた場合と、Windows（パッケージマネージャーはプログラムだけを入れます）が対象です。
パッケージが入れるのと同じユニットや rc.d のスクリプトを書き込みます（[システムを変更するコマンド](./system-changes)）。
アーカイブを手で展開した場合とインストールスクリプトでは、プログラムは指定した場所に置きます。ほかの行は変わりません。

#### 変換するユーザー {#service-user}

image/next は **Web サーバーのユーザー**で動きます。Apache を実行し、たいていはコンテンツを所有しているユーザーです。
書き込んだ次世代版は設定を足さなくても Web サーバーが読めます。サイトのディレクトリ（`/var/lib/imagenext/<site>/`）も
このユーザーに渡します。image/next 専用の `imagenext` ユーザーはありません。`imagenext-watch` と `imagenext-server` の
ユニット（`gen systemd` の出力も）、cron から実行する `imagenext-batch`（`sudo -u www-data imagenext-batch run …`、または
`www-data` の crontab）に当てはまります。

サイトを別のユーザーが配信している場合（RHEL 互換の OS で nginx を使う場合など）は変更します。

```sh
sudo systemctl edit imagenext-watch     # Linux：ドロップイン
```

```ini
[Service]
User=nginx
Group=nginx
```

FreeBSD では `sysrc imagenext_watch_user=<ユーザー>` を設定します（Web サーバーは `imagenext_server_user`）。
`group`・`file_mode`・`dir_mode`（[権限](#権限)）が要るのは、Web サーバー以外のユーザーが変換する場合だけです。

#### FreeBSD のサービス {#freebsd-services}

`imagenext-watch` と `imagenext-server` のパッケージは、`apache24` の port と同じように rc.d のスクリプトを入れます。
`rc.conf` で有効にするまでは動きません。

```sh
cp /usr/local/etc/imagenext/watch.toml.sample /usr/local/etc/imagenext/watch.toml   # その後で編集する
sysrc imagenext_watch_enable=YES
service imagenext_watch start
```

| `rc.conf` の変数 | 既定値 |
|---|---|
| `imagenext_watch_enable` | `NO` |
| `imagenext_watch_config` | `/usr/local/etc/imagenext/watch.toml` |
| `imagenext_watch_user` | `www` |
| `imagenext_watch_flags` | 空（コマンドラインに足すオプション） |

Web サーバーにも `imagenext_server_` で始まる同じ変数があります（設定ファイルは `/usr/local/etc/imagenext/server.toml`）。
スクリプトは `/var/db/imagenext` の下にサイトのディレクトリを root で作り、そのユーザーでプログラムを `daemon(8)` 経由で
起動します。`-r` は異常終了したときに再起動し（systemd の `Restart=on-failure` と同じです）、`-P` は `/var/run` に PID
ファイルを書きます。`daemon(8)` 自身は root のまま、プログラムだけをそのユーザーで動かす（`-u`）ので、PID ファイルは root の
もので、Web サーバーのユーザーが `service stop` の宛先をほかのプロセスへ差し替えることはできません。ログは `/var/log/imagenext-watch.log` と `/var/log/imagenext-server.log` に書き（`apache24` の port が
`/var/log/httpd-*.log` に書くのと同じです）、各パッケージが `/usr/local/etc/newsyslog.conf.d/` に入れる `imagenext-watch.conf`・`imagenext-server.conf` によって
`newsyslog` がローテーションします。編集した `.toml` は、アップグレードしても `pkg` がそのまま残します。

jail では、Web サーバーを動かしている jail の中に image/next を入れて動かします。ホストから jail のファイルを監視する
構成はサポートしません。

## 監視サービス・バッチ処理・Web サーバーが読むファイル {#バッチ処理と-web-サーバーが読むファイル}

1. `--config <path>`
2. 環境変数 `IMAGENEXT_CONFIG`
3. `/etc/imagenext/watch.toml`・`/etc/imagenext/batch.toml`・`/etc/imagenext/server.toml`（ほかの OS では
   [その OS の設定のディレクトリ](#per-operating-system)。Windows なら `%ProgramData%\imagenext\…`）

ファイルの中の相対パスは、そのファイルのあるディレクトリを基準にします。

`imagenext-batch` は、ファイルなしでも動きます。`--root <dir>`（必要なら `--cache <dir>` と `--state <dir>` も）がファイルの
代わりになり、ほかの設定はすべて既定値になります。手早く試すときや cron の1行に向いています。
`imagenext-watch` は必ずファイルを使います。

## 設定が変換プログラムに届くまで

どの形態も、それぞれの書き方の設定を読み、共通の処理に渡します。Apache と nginx のモジュールは共通の処理と
リンクしているので、そのまま渡します。共通の処理が値を検査し（エラーは `apachectl configtest` / `nginx -t` に出ます）、
既定値も埋めた実際の設定を `<state_dir>/effective.toml` に書き出します。書き出すのは次のときです。

- 起動時と再読み込みのたび（モジュールと Web サーバー）。最初の変換の前からファイルがあるようにするためです。
- 同梱の変換プログラムを起動する前で、設定がファイルと違うとき。リクエストごとに読まれる Apache の `.htaccess` の設定と、
  `config.php` とファイルを比べる PHP は、これで反映されます。

同梱の変換プログラムはこのファイルを読みます。[`imagenext-batch`](../batch/cli) でほかの形態のキャッシュを保守するときも、
このファイルを指定すれば、その形態の設定とディレクトリで動きます。

```sh
imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

## 時間の書き方

時間を表す設定（`short_cache`・`long_cache`・`revalidate`・`error_cache`・`origin_timeout`・`settle`、間隔で書いた `inventory`）と
コマンドの `--max-time` は、単位を付けて書けます。単位がなければ秒として扱います。

| 単位 | 意味 | 例 |
|---|---|---|
| `s` | 秒 | `"5s"` |
| `m` | 分 | `"5m"` |
| `h` | 時間 | `"2h"` |
| `d` | 日 | `"1d"` |
| （なし） | 秒 | `300`、`"300"` |

`"1h30m"` のように組み合わせることもできます。TOML では、単位付きの値は文字列（`"2h"`）、単位のない値は
数値（`300`）でも文字列でも構いません。負の値、小数、未知の単位、100 年（`"36500d"`）を超える値はエラーにします。

## サイズの書き方

`min_free`・`min_size`・`max_size` は、単位 `KB`・`MB`・`GB` を付けたサイズで書きます。1024 倍ごとに数えます（`"1GB"` は 1024 MB）。`"0"` で
確認をやめます。負の値、小数、未知の単位はエラーにします。

## 変換

| キー | 既定値 | |
|---|---|---|
| `policy` | `"webp"` | `webp`・`avif`・`smallest`（両方を符号化し、WebP は残し、AVIF は小さい場合だけ残す）。[変換の方針](../guide/policies)を参照。 |
| `min_saving` | `0.05` | オリジナルよりこの割合以上小さい場合だけ次世代版を採用します。 |
| `extensions` | `["jpg", "jpeg", "png", "gif"]` | 入力の拡張子。大文字小文字を区別しません。`jpe`・`jfif` も指定できます。モジュールは、この拡張子のリクエストだけを扱います。 |
| `exclude` | `[]` | 変換しない `root` からの相対パスのグロブ。例: `"uploads/raw/**"`（[一部の画像を元のまま配信する](#keep-as-is)）。大文字と小文字を Linux と FreeBSD では区別し、Windows と macOS では区別しません（ファイルシステムと同じ） |
| `icc` | `"keep"` | `keep` は RGB の ICC プロファイルを埋め込み、`convert-to-srgb` は sRGB の画素に変換します。 |
| `webp` → `quality` | `80` | JPEG と、`lossless_png = false` のときの PNG の `cwebp -q`。GIF は常に可逆です。 |
| `webp` → `lossless_png` | `true` | PNG を可逆で符号化します（`cwebp -lossless`）。`false` にすると `quality` で非可逆に符号化し、写真に近い PNG では小さくなります。 |
| `avif` → `preset` | `"balanced"` | `balanced`・`compact`（最も遅く、最も小さい）・`fast`。 |
| `avif` → `quality` | `60` | `avifenc -q`。 |
| `avif` → `threads` | `0` | 1枚あたりの AVIF エンコーダのスレッド数。`0` はプリセットの既定値。 |

隠しファイルと隠しディレクトリ（`.` で始まる部分を含むもの）は変換しません。

## 上限

| キー | 既定値 | |
|---|---|---|
| `max_pixels` | `50000000` | これより大きい画像は変換しません（展開爆弾への対策）。 |
| `max_frames` | `10000` | GIF のフレーム数。フレーム数 × 画面の合計は `max_pixels` の 20 倍までです。 |
| `min_size` | `"5KB"` | この大きさ以下のオリジナルは変換せず、そのまま配信します（得られるものが小さいため）。`"0"` で下限なし。 |
| `max_size` | `"10MB"` | これより大きいオリジナルは変換せず、そのまま配信します。`"0"` で上限なし（Web サーバーのプロキシモードが写しを保存するのは 64MB まで）。 |
| `compare_inode` | `false` | オリジナルが変わったかの判定に、inode とデバイスも使います。サイズと日時が同じまま置き換えられたファイルも検出できますが、サイトを別のディスクへ移すとすべて変換し直しになります。Windows では使えません。 |

## 記録

| キー | 既定値 | |
|---|---|---|
| `records` | `"auto"` | `auto`：記録のデータベースを開ければ使い、開けなければファイルだけで判断します。`off`：ファイルだけ。[ファイルが基本、記録で上乗せ](../guide/how-it-works#freshness)を参照。PHP は使いません。 |
| `records_map_size_mb` | `1024`（Windows は `64`） | 記録のデータベースの初期サイズ。必要に応じて広がります。 |
| `records_max_readers` | `1022` | 同時に読み取るプロセスの数（Apache の子プロセス、nginx のワーカー）。 |

## キャッシュのヘッダー

ブラウザと CDN が応答を保持してよい時間です（`Cache-Control: public, max-age=<n>`、`<n>` は秒）。自分で応答を返す
形態（Web サーバー、PHP、Apache・nginx モジュール）が使います。バッチ処理では、キャッシュのヘッダーは Web サーバーの
設定に任せます。指定しなければ（既定）、`Cache-Control` は送りません。CDN やキャッシュするプロキシを前に置くときは、
両方を指定してください（[HTTP の応答](./http#キャッシュのヘッダー)）。

| キー | 既定値 | |
|---|---|---|
| `short_cache` | なし | **短いキャッシュ**：次世代版を作っている間に返すオリジナル。クライアントはすぐに戻ってきて次世代版を受け取ります。目安は `"5s"`。 |
| `long_cache` | なし | **長いキャッシュ**：次世代版と、そのまま配信し続けるオリジナル（クライアントが形式を受け取れない、または変換しない画像）。目安は `"1d"`。 |

## 処理

| キー | 既定値 | |
|---|---|---|
| `jobs` | `1` | 同時に変換する画像の数。小さなサーバーでは `1` のままにしてください。 |
| `min_free` | `"1GB"` | `cache_dir` のあるファイルシステムの空き容量がこれを下回る間、変換を止めます（[サイズ](#サイズの書き方)。`"0"` で無効）。下記を参照。 |
| `debug_header` | `false` | Web サーバーとモジュール：判断の内容を `X-Imagenext` で返します。 |

空き容量が `min_free` を下回っている間は何も変換せず、オリジナルを配信します。ログには一度だけ `disk.low`（warn）を、
容量が戻ったら `disk.ok` を出します。確認の負荷は小さく、リクエストごとには行いません。

- 変換プログラム（監視サービス、バッチ処理、各形態に同梱の変換プログラム）は、画像1枚ごとに変換を始める前に確かめます。
- `imagenext-watch` は待機中も1分ごとに、`imagenext-batch` は開始時と画像の合間に確かめます。
- モジュールと `imagenext-server` は画像のリクエスト100件ごとに確かめ、容量が足りない間は変換を始めません。
- PHP は変換プログラムを起動する前に確かめます。

`status` は空き容量と、変換を止めているかどうかを表示します。

## ログ

| キー | 既定値 | |
|---|---|---|
| `log` → `level` | `"info"` | `error`・`warn`・`info`・`debug`。 |
| `log` → `format` | `"text"` | `text` または `json`（JSON Lines）。 |
| `log` → `file` | `""` | 空なら形態ごとの既定の出力先。[ログ](./logging)を参照。 |
| `log` → `max_size_mb` | `10` | `file` をこのサイズで切り替えます。 |
| `log` → `keep` | `5` | 残す古いファイルの数。 |

## 形態ごとの設定

1つの形態だけが読む設定です。それぞれの形態のドキュメントで説明します。

| 形態 | キー |
|---|---|
| 監視サービス | `inventory`（cron 式、`@hourly` / `@daily`、または `"4h"` のような間隔。既定は `"0 3 * * *"`、FreeBSD では `"1h"`）、`settle`（既定は `"2s"`）（[はじめかた](../watch/get-started)） |
| Web サーバー | `listen`・`origin`・`origin_host`・`origin_timeout`・`error_cache`・`revalidate`（[設定](../server/configuration)） |
| PHP | `admin_token_sha256`・`background`・`serve`（`php` か `direct`）（[設定](../php/configuration)） |
| Apache モジュール | `ImageNext On\|Off`（[設定](../apache-module/configuration)） |
| nginx モジュール | `location` の中の `imagenext off;`（[設定](../nginx-module/configuration)） |

## リセットが必要な設定

変換の設定（`policy`・`min_saving`・`extensions`・`icc`・`webp`、`threads` を除く `avif`）と上限は、変換の結果を変えます。
変えたあとは、`imagenext-batch check` がキャッシュは別の設定で作られたと報告します。`imagenext-batch reset` を実行して
変換し直してください。imagenext-watch・imagenext-server・モジュールの変換プログラムは自分でキャッシュをリセットします
（`config.stale`）。それまでは今ある次世代版を返しつつ、リクエストのたびに変換を求めます（[配信の判断](../guide/how-it-works#配信の判断)）。
PHP も自分でリセットして作り直し、各画像を変換し直すまではオリジナルを返します（[PHP：設定を変えたら](../php/configuration#changing-settings)）。
ほかの設定はすぐに反映されます。

## 一部の画像を元のまま配信する {#keep-as-is}

読者にそのままのバイトで届けたい画像（形式や画質を比べるページの画像、オリジナルの写真の配布など）は `exclude` に
入れます。そのリクエストには、常にオリジナルを返します。次の2つを組み合わせると便利です。

- **新しい画像には命名規則:** `exclude = ["*.raw.*"]` とすると、ルート以下のどこにある `name.raw.jpg` も
  元のまま配信します（`*` は `/` にも一致します）。設定を変えずに、書き手がファイル名で除外を選べます。
- **公開済みの画像には一覧:** URL を変えたくない画像は、`root` からの相対パスで並べます。名前に含まれる
  `[` `]` `{` `}` `*` `?` は角かっこで囲んでエスケープします（`a[1].jpg` なら `"a[[]1].jpg"`）。

解釈できないパターンは設定のエラーです（`check` は終了コード `2`）。黙って無視することはありません。除外する前に
作られた次世代版は、次の一括変換またはインベントリ（`prune`）で消えます。それまでは、次世代版の有無だけで配信する
規則がまだ返すことがあります。

## 設定例

同じ設定を、それぞれの書き方で示します。

::: code-group

```toml [batch.toml]
root = "/var/www/html"
policy = "webp"
min_saving = 0.05
exclude = ["private/**"]
jobs = 1

[webp]
quality = 80
```

```apache [Apache]
<VirtualHost *:443>
    DocumentRoot /var/www/html
    ImageNext            On
    ImageNextPolicy      webp
    ImageNextMinSaving   0.05
    ImageNextExclude     private/**
    ImageNextShortCache  5s
    ImageNextLongCache   1d
    ImageNextWebpQuality 80
</VirtualHost>
```

```nginx [nginx]
server {
    root /var/www/html;

    imagenext {
        policy      webp;
        min_saving  0.05;
        exclude     private/**;
        short_cache 5s;
        long_cache  1d;
        webp {
            quality 80;
        }
    }
}
```

```php [config.php]
<?php
return [
    'policy'      => 'webp',
    'min_saving'  => 0.05,
    'exclude'     => ['private/**'],
    'short_cache' => '5s',
    'long_cache'  => '1d',
    'webp'        => ['quality' => 80],
];
```

:::
