---
title: "インストール"
description: "Linux・FreeBSD・macOS・Windows 向けの image/next のパッケージです。pkg.imagenext.net の apt・dnf・pkg のリポジトリ、AUR、Homebrew、winget、Chocolatey、Scoop、インストールスクリプト、アーカイブの使い方を説明します。"
---

# インストール

image/next は Linux・FreeBSD・Windows で動き、それぞれのプラットフォームのパッケージマネージャーで導入します。
macOS（arm64）向けのプログラムも開発とテストのために用意しますが、本番環境の対象ではありません。
パッケージはまず、プロジェクトが自ら運営するチャネル（**pkg.imagenext.net** の apt・dnf・FreeBSD pkg のリポジトリ、
Homebrew の tap、Scoop の bucket）と、マニフェストを受け付ける公開のカタログ（AUR、winget、Chocolatey）で配布します。
レンタルサーバーやそれ以外の環境は、インストールスクリプトかアーカイブで導入します。リポジトリとアーカイブは、
リリースのたびに CI が作って署名し、静的なファイルとして配信します。

## パッケージの一覧

| 形態 | Debian・Ubuntu（apt） | RHEL 互換（dnf） | FreeBSD（pkg） | macOS（Homebrew。テスト用） | Windows | そのほか |
|---|---|---|---|---|---|---|
| [バッチ処理](../batch/) | `imagenext-batch` | `imagenext-batch` | `imagenext-batch` | `imagenext-batch` | `imagenext-batch` | AUR・スクリプト・アーカイブ |
| [PHP](../php/) | — | — | — | — | — | アーカイブ（zip） |
| [監視サービス](../watch/) | `imagenext-watch` | `imagenext-watch` | `imagenext-watch` | `imagenext-watch` | `imagenext-watch` | AUR・スクリプト・アーカイブ |
| [Apache モジュール](../apache-module/) | `libapache2-mod-imagenext` | `mod_imagenext` | `ap24-mod_imagenext` | — | — | — |
| [nginx モジュール](../nginx-module/) | `libnginx-mod-http-imagenext` | `nginx-module-imagenext` | アーカイブ | — | — | — |
| [Web サーバー](../server/) | `imagenext-server` | `imagenext-server` | `imagenext-server` | `imagenext-server` | `imagenext-server` | AUR・スクリプト・アーカイブ |

- **PHP** はサイトにアップロードする zip です。レンタルサーバーにはパッケージマネージャーがないためです。Composer のパッケージはありません。
- **Apache モジュール**は、FreeBSD では ports の `apache24` に合わせて作ります。
- **nginx モジュール**は、ディストリの nginx の版に合わせて作ります。nginx の動的モジュールは読み込む nginx と版が完全に
  一致している必要があり、FreeBSD にはパッケージの系統が2つ（quarterly と latest）あるため、FreeBSD では当面アーカイブで
  配布します。`www/nginx` の port のオプションにすることを目指しています。
- モジュールは macOS と Windows 向けには作りません。
- **macOS** のパッケージは、image/next を手元で試すためのものです。`imagenext-watch` と `imagenext-server` はサービスに
  せず、フォアグラウンドで実行します。

どのパッケージも単独で動きます。`imagenext-watch` と `imagenext-batch` は同じ変換を行い、同じ Web サーバーの規則を出力します。
サービスを動かせるなら `imagenext-watch` を、動かせない場所（レンタルサーバー、cron、デプロイのフック）では `imagenext-batch` を
導入してください。モジュールは変換プログラム（`/usr/libexec/imagenext/apache/imagenext-convert`・`…/nginx/imagenext-convert`。両方のモジュールを同時に導入できます）を同梱しており、
`imagenext-batch` は必要ありません。一緒に導入すると、`run`・`status`・`explain`・`reset` が使えるようになります。

ブラウザで <https://pkg.imagenext.net/> を開くと、パッケージごとの版・ダウンロード・導入のコマンドを確認できます。

## パッケージマネージャー {#package-managers}

| OS | 配布のチャネル（先に用意するもの） | 目標：プラットフォーム自身のリポジトリ |
|---|---|---|
| Debian・Ubuntu | pkg.imagenext.net の apt リポジトリ | Debian の main（Ubuntu はそれを引き継ぐ） |
| RHEL 互換・Fedora | pkg.imagenext.net の dnf リポジトリ（el 8・9・10） | Fedora、続いて EPEL |
| Arch Linux | AUR（`imagenext-batch-bin`・`imagenext-watch-bin`・`imagenext-server-bin`） | —（AUR が Arch のコミュニティのチャネル） |
| FreeBSD 14・15 | pkg.imagenext.net の pkg リポジトリ（`FreeBSD:<major>:<arch>`） | FreeBSD ports（`graphics/imagenext-batch` など） |
| macOS 13 以降（テスト用） | Homebrew の tap `imagenext/tap` | — |
| Windows | winget、Chocolatey（コミュニティのリポジトリ）、Scoop の bucket `imagenext/scoop-bucket` の公開までは `install.ps1` | Scoop の extras |

プラットフォーム自身のリポジトリに収録されるかどうかは、それぞれのプロジェクトのレビューしだいなので、時期は定めていません。
収録されるまでは左の列のチャネルを使ってください。収録されたあとは、どちらを使ってもかまいません。レビューのために
リリースごとに公開するもの（ソースアーカイブ、man ページ、再現可能なビルド）は[配布](../project/support#distribution)を参照してください。

## 対応する環境

| | 版 | アーキテクチャ |
|---|---|---|
| Debian | 12（bookworm）、13（trixie） | amd64、arm64 |
| Ubuntu | 22.04（jammy）、24.04（noble） | amd64、arm64 |
| RHEL 互換（RHEL、Rocky Linux、AlmaLinux など） | 8、9、10 | x86_64、aarch64 |
| Arch Linux | ローリングリリース | x86_64 |
| FreeBSD | 14、15 | amd64、arm64 |
| macOS（開発・テスト用） | 13 以降 | arm64 |
| Windows | 10、11、Server 2019 以降 | x64 |

Linux 向けの `imagenext-watch`・`imagenext-batch`・`imagenext-server` は静的リンクのバイナリなので、表にない Linux でも
アーカイブで動きます。モジュールは、ディストリと Web サーバーの版ごとに作るため、表にある環境だけに対応します。

OS ごとのプログラム・設定・サイトのディレクトリ・サービス・ログの場所と、image/next を実行するユーザーは
[OS ごとの場所](../reference/configuration#per-operating-system)を参照してください。

## Debian・Ubuntu（apt）

リポジトリを一度登録すれば、以後は `apt` で導入と更新ができます。

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://pkg.imagenext.net/imagenext.asc | sudo tee /etc/apt/keyrings/imagenext.asc > /dev/null
. /etc/os-release
sudo tee /etc/apt/sources.list.d/imagenext.sources > /dev/null <<EOF
Types: deb
URIs: https://pkg.imagenext.net/apt
Suites: ${VERSION_CODENAME}
Components: main
Signed-By: /etc/apt/keyrings/imagenext.asc
EOF
sudo apt update
sudo apt install imagenext-batch
```

リポジトリはディストリの版ごとに分かれています（`Suites` に `bookworm`・`noble` などのコード名が入ります）。

## RHEL 互換（dnf）

```sh
sudo curl -fsSL -o /etc/yum.repos.d/imagenext.repo https://pkg.imagenext.net/rpm/imagenext.repo
sudo dnf install imagenext-batch
```

`imagenext.repo` の内容は次のとおりです。`$releasever` によって、OS の版に合ったリポジトリを使います。

```ini
[imagenext]
name=image/next
baseurl=https://pkg.imagenext.net/rpm/el/$releasever/$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://pkg.imagenext.net/imagenext.asc
```

## Arch Linux（AUR）

```sh
yay -S imagenext-batch-bin      # ほかの AUR ヘルパー、または git clone して makepkg -si でもよい
```

`-bin` のパッケージは、pkg.imagenext.net の Linux 向けアーカイブをチェックサムを確かめてから詰め直したものです。

## FreeBSD（pkg）

リポジトリを一度登録すれば、以後は `pkg` で導入と更新ができます。

```sh
mkdir -p /usr/local/etc/pkg/repos /usr/local/etc/pkg/keys
fetch -o /usr/local/etc/pkg/keys/imagenext.pub https://pkg.imagenext.net/freebsd/imagenext.pub
cat > /usr/local/etc/pkg/repos/imagenext.conf <<'CONF'
imagenext: {
  url: "https://pkg.imagenext.net/freebsd/${ABI}",
  signature_type: "pubkey",
  pubkey: "/usr/local/etc/pkg/keys/imagenext.pub",
  enabled: yes
}
CONF
pkg update
pkg install imagenext-batch
```

`${ABI}` によって、リリースとアーキテクチャに合ったリポジトリ（`FreeBSD:14:amd64`、`FreeBSD:15:aarch64` など）を使います。
Apache モジュールは `ap24-mod_imagenext` です。nginx モジュールは当面[アーカイブ](#アーカイブ)で配布します。

`apache24` の port と同じように、`imagenext-watch` と `imagenext-server` は rc.d のスクリプトを入れます。`rc.conf` で
有効にするまでは動きません。設定はコピーして使う `.toml.sample` を置きます
（[FreeBSD のサービス](../reference/configuration#freebsd-services)）。

## macOS（Homebrew）

```sh
brew install imagenext/tap/imagenext-batch
```

tap は最初の導入のときに追加されます。プログラムは `$(brew --prefix)/bin`（`/opt/homebrew/bin`）に置きます。tap には
手元で試すための `imagenext-batch`・`imagenext-watch`・`imagenext-server` があります。macOS にはサービスがないので、
`imagenext-watch` と `imagenext-server` はフォアグラウンドで実行します。

## パッケージが置くもの

| | 場所 |
|---|---|
| プログラム | `/usr/bin/imagenext-watch`、`/usr/bin/imagenext-batch`、`/usr/bin/imagenext-server` |
| 設定 | `/etc/imagenext/watch.toml`、`/etc/imagenext/batch.toml`、`/etc/imagenext/server.toml`（更新しても上書きしません）。モジュールは Apache・nginx の設定に書きます |
| キャッシュと状態 | `/var/lib/imagenext/`（root、`0755`）。その下にサイトごとのディレクトリ `/var/lib/imagenext/<site>/` を置き、そのサイトのすべてのパッケージが共有します。監視サービスとバッチ処理がここに置くのは状態だけで、次世代版は `<root>/imagenext` に置きます（[既定値](../reference/configuration#形態ごとの既定値)） |
| サービス | `imagenext-watch.service` と `imagenext-server.service`。無効の状態で入れ、[Web サーバーのユーザー](../reference/configuration#service-user)（Debian・Ubuntu は `www-data`、RHEL 互換は `apache`）で実行します |
| モジュール | ディストリの Apache・nginx のモジュールのディレクトリと、それを読み込む設定 |

これは Linux の場所です。FreeBSD・macOS・Windows ではそれぞれの場所を使います
（[OS ごとの場所](../reference/configuration#per-operating-system)）。たとえば FreeBSD では `/usr/local/etc/imagenext` と
`/var/db/imagenext`、rc.d のスクリプト `imagenext_watch`・`imagenext_server` です。Linux と FreeBSD のパッケージは
サービスを含みます。`service install` は、アーカイブで入れた場合と、パッケージマネージャーがプログラムだけを入れる
Windows のためのものです。

サイトのディレクトリは、最初に root の権限で作られ、変換するユーザー（Web サーバーのユーザー）に渡されます。作るのは、
モジュールのマスタープロセス（起動時）、`imagenext-watch` と `imagenext-server` のユニットや rc.d のスクリプト（プログラムの
起動の前）、`service install`、root で実行した `imagenext-batch` です。

導入しただけでは、どのサービスも起動しません。設定を書いてから、有効にして起動してください。

```sh
sudo systemctl enable --now imagenext-watch          # Linux（または imagenext-server）
sysrc imagenext_watch_enable=YES && service imagenext_watch start   # FreeBSD
```

Windows とアーカイブでは、先に `service install` で登録します。

## SELinux {#selinux}

RHEL 系のシステムでは、モジュールと Web サーバーのパッケージ（`mod_imagenext`・`nginx-module-imagenext`・`imagenext-server`）が
SELinux のポリシーモジュールも入れます。`imagenext-batch` と `imagenext-watch` には不要です。ポリシーは `/var/lib/imagenext` に
ラベル（`imagenext_var_lib_t`）を付けて Web サーバー（`httpd_t` ドメイン。Apache・nginx・PHP）がそこに書き込むことを許可し、
`imagenext-server` の既定のポート 8090 にラベル（`imagenext_port_t`）を付けて Web サーバーが接続できるようにします。導入時の
読み込みに 10〜20 秒かかり、その間 dnf が止まって見えます。ディレクトリとポートを既定のまま使うなら、何もする必要はありません。

別の場所に移した `cache_dir` や `state_dir` には、同じラベル `imagenext_var_lib_t` を付けてください。`semanage` は
`policycoreutils-python-utils` に含まれ、最小構成のインストールにはありません。

```sh
sudo dnf install policycoreutils-python-utils
sudo semanage fcontext -a -t imagenext_var_lib_t '/srv/imagenext(/.*)?'
sudo restorecon -R /srv/imagenext
```

ディレクトリに書き込めないとき、`check` は SELinux による拒否を原因の候補として報告します。
[トラブルシューティング](../operations/troubleshooting#selinux-denies-access)を参照してください。

## Windows

winget・Chocolatey・Scoop のパッケージはまだ公開していません。公開までは、**管理者として実行した** PowerShell で
スクリプトを使って導入してください。

```powershell
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

チェックサムを確かめ、`%ProgramFiles%\imagenext`（サービスが実行するプログラムと同じく、管理者だけが書き込める場所）に導入し、
そのフォルダーをマシンの PATH に加えます。導入したら PowerShell を開き直してください。このマニュアルの例は、プログラムを
名前（`imagenext-batch`）で呼び出します。

公開後は、パッケージマネージャーでも同じアーカイブを導入できます。

```powershell
winget install imagenext.imagenext-batch
choco install imagenext-batch
scoop bucket add imagenext https://github.com/imagenext/scoop-bucket; scoop install imagenext/imagenext-batch
```

`imagenext-watch` と `imagenext-server` も同じ方法で導入し、サービスとして登録します
（[監視サービス](../watch/operations#サービス)、[Web サーバー](../server/operations#サービスとして登録する)）。

## インストールスクリプト

root 権限のないレンタルサーバーや、上のパッケージマネージャーが使えないシステムでは、スクリプトが OS とアーキテクチャに
合ったアーカイブを取得し、チェックサムを確かめてから展開します。リポジトリは登録しません。

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch
# root 権限がない場合は、置き場所を指定する
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch --dir "$HOME/bin"
# 版を指定する
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch --version 1.4.0
```

```powershell
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

置き場所の既定は、root なら `/usr/local/bin`、それ以外は `~/.local/bin` です。`install.ps1` は管理者なら `%ProgramFiles%\imagenext` です。実行する前に中身を確かめたい場合は、
`curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | less` で読めます。

## バージョン

すべてのパッケージを、1つの版でまとめてリリースします。image/next 1.4.0 は、`imagenext-batch` 1.4.0、`imagenext-server`
1.4.0 などからなり、そのリリースで変わらなかったパッケージも同じ版になります。リリースノートは全パッケージで1つです
（GitHub のリリースのタグは `v1.4.0`）。キャッシュを共有するパッケージを同時に更新する必要はありません。揃っている
必要があるのは版ではなく、キャッシュの構成です。

`version` は、そのパッケージが何から作られているかを表示します。読み書きする
[キャッシュの構成の版](../operations/upgrades#キャッシュを共有する) もここでわかります。

```text
$ imagenext-batch version
imagenext-batch 1.0.2
core 1.0.2, cache layout 3
libwebp 1.6.0, libavif 1.4.1, aom 3.13.2
```

これは同梱のエンコーダーの版です。ディストリ自身のパッケージのように、システムのライブラリを使ってビルドしたものは、
そのライブラリの版を表示します。[配布](../project/support#distribution)を参照してください。

## アーカイブ

アーカイブは `https://pkg.imagenext.net/download/<パッケージ>/<版>/` に置きます。同じファイルを、そのパッケージの
GitHub のリリースにも添付します。

```text
https://pkg.imagenext.net/download/
├── imagenext-batch/
│   ├── latest/                                   → 最新版へ転送
│   └── 1.4.0/
│       ├── imagenext-batch_1.4.0_linux_amd64.tar.gz
│       ├── imagenext-batch_1.4.0_linux_arm64.tar.gz
│       ├── imagenext-batch_1.4.0_freebsd_amd64.tar.gz
│       ├── imagenext-batch_1.4.0_freebsd_arm64.tar.gz
│       ├── imagenext-batch_1.4.0_darwin_arm64.tar.gz
│       ├── imagenext-batch_1.4.0_windows_amd64.zip
│       ├── imagenext-batch_1.4.0_amd64.deb      ← インターネットにつながらないサーバー向け
│       ├── imagenext-batch-1.4.0-1.x86_64.rpm
│       ├── imagenext-batch-v1.4.0-src.tar.gz    ← ソース。オフラインでビルドできる
│       ├── SHA256SUMS
│       └── SHA256SUMS.asc
├── imagenext-watch/
├── imagenext-server/
├── imagenext-php/
└── nginx-module-imagenext/                      ← FreeBSD 向け。nginx の版ごとに作る
```

手で取得したファイルは、チェックサムと署名を確かめてから使ってください。

```sh
sha256sum --ignore-missing -c SHA256SUMS
gpg --verify SHA256SUMS.asc SHA256SUMS
```

## 署名の鍵

リポジトリの索引、パッケージ、`SHA256SUMS` は、同じ鍵で署名します。鍵は
`https://pkg.imagenext.net/imagenext.asc` にあります。FreeBSD の pkg リポジトリは pkg 独自の形式で署名し、その公開鍵は
`https://pkg.imagenext.net/freebsd/imagenext.pub` にあります。

| 鍵 | フィンガープリント |
|---|---|
| OpenPGP（`imagenext.asc`、「image/next packages」、期限 2028-12-19） | `0038 487C AFB5 3C19 5CBE 25E9 3B9B 88E0 90BF 00CE` |
| FreeBSD pkg（`imagenext.pub`、DER 形式の公開鍵の SHA-256） | `46fc834be8c3452b9fd35bec4087fc7f9bc8aa53297baa3ce421f69988f43d38` |

鍵を更新するときは、期限の前に新しい鍵を同じ URL に置き、リリースノートで知らせます。

## 更新

```sh
sudo apt update && sudo apt upgrade     # Debian・Ubuntu
sudo dnf upgrade                        # RHEL 互換
pkg upgrade                             # FreeBSD
brew upgrade                            # macOS
```

```powershell
# Windows: install.ps1 をもう一度実行する（公開後は winget upgrade / choco upgrade / scoop update）
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

モジュールと `imagenext-batch` のように1つのキャッシュを共有するパッケージは、同じ版である必要はありません。
キャッシュの構成の版が同じなら一緒に動きます（[キャッシュを共有する](../operations/upgrades#キャッシュを共有する)）。
OS の自動更新（unattended-upgrades、dnf-automatic）で更新する方法は、[自動で更新する](../operations/upgrades#automatic-updates)
を参照してください。
版を固定する場合は `apt install imagenext-batch=1.4.0-1`、`dnf install imagenext-batch-1.4.0` のように指定します。更新したときに起きることは
[更新とリセット](../operations/upgrades) を参照してください。

## 削除

```sh
sudo apt remove imagenext-batch      # apt purge なら設定も削除する
sudo dnf remove imagenext-batch
pkg delete imagenext-batch           # FreeBSD
brew uninstall imagenext-batch       # macOS
```

パッケージを削除しても、キャッシュと状態のディレクトリ（次世代版と記録）は残ります。サイトから image/next を取り除くときは、
次の順に進めてください。

1. Web サーバーの規則（生成した規則、`ImageNext Off`、`imagenext { }` ブロック、PHP の書き換えのブロック）を削除し、
   Web サーバーを再読み込みします。
2. サービスを止めて無効にし（`systemctl disable --now imagenext-watch` または `imagenext-server`。FreeBSD では
   `service imagenext_watch stop` と `sysrc -x imagenext_watch_enable`）、または `imagenext-batch` の cron の行を削除してから、
   パッケージを削除します。アーカイブで入れた場合と Windows では、`service uninstall` でサービスを削除します。
3. `cache_dir` と `state_dir`（Linux ではたとえば `<root>/imagenext` と `/var/lib/imagenext/<site>`）を削除します。

逆の順にすると、規則が削除済みのファイルを指したり（存在を確かめる規則なら害はありませんが、紛らわしくなります）、
モジュールが削除したディレクトリに変換しようとしたりします。
