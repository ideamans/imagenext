---
title: "インストール"
description: "imagenext-batch を Debian・Ubuntu・RHEL 互換・FreeBSD・Windows、root のないレンタルサーバーにインストールします。"
---

# インストール

インストールするのは `imagenext-batch` というプログラム1つです。下からお使いのシステムを選んでください。どれも1分ほどで終わります。
インストールしただけでは何も動きません。変換するタイミング（cron・デプロイ・手動）は、あとで決めます。

## Debian・Ubuntu

Debian 12・13、Ubuntu 22.04・24.04（amd64・arm64）。最初にリポジトリを追加してから、インストールします。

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

## RHEL・Rocky Linux・AlmaLinux・Amazon Linux

バージョン 8・9・10 と Amazon Linux 2023（x86_64・aarch64）:

```sh
sudo curl -fsSL -o /etc/yum.repos.d/imagenext.repo https://pkg.imagenext.net/rpm/imagenext.repo
sudo dnf install imagenext-batch
```

## FreeBSD

FreeBSD 14・15（amd64）。root で実行します。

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

## Windows

Windows 10・11、Windows Server 2019 以降。**管理者として実行した** PowerShell で:

```powershell
& ([scriptblock]::Create((irm https://pkg.imagenext.net/install.ps1))) imagenext-batch
```

プログラムは `%ProgramFiles%\imagenext` に入り、PATH にも追加されます。終わったら PowerShell を開き直してください。

## レンタルサーバー・その他のシステム

SSH は使えるが root がない場合は、ホームディレクトリに入れます。

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch --dir "$HOME/bin"
```

上にないほかの Linux や、手元の macOS で試すときにも使えます。SSH が使えない場合は
[はじめかた](./get-started#shared-hosting-without-ssh)を参照してください。

## 動作の確認

```sh
imagenext-batch version
```

```text
imagenext-batch 1.0.3
core 1.0.3, cache layout 3
libwebp 1.6.0, libavif 1.4.1, aom 3.13.2
```

パッケージでインストールすると、記入するための設定ファイル `/etc/imagenext/batch.toml`
（FreeBSD は `/usr/local/etc/imagenext/batch.toml`）も置かれます。次は[はじめかた](./get-started#configure)の設定の手順です。

## 更新

```sh
sudo apt update && sudo apt upgrade     # Debian・Ubuntu
sudo dnf upgrade                        # RHEL 互換
pkg upgrade                             # FreeBSD
```

Windows とレンタルサーバーでは、インストールと同じコマンドをもう一度実行します。設定ファイルはそのまま残ります。
更新したら `imagenext-batch check` を実行してください。変換のしかたが変わるリリースだった場合は、
`imagenext-batch reset` のあと `run` を実行するよう案内が出ます。

## アンインストール

1. Web サーバーから image/next の設定を外し、Web サーバーを再読み込みします。
2. `imagenext-batch` を実行している cron の行（またはデプロイの手順）を消します。
3. プログラムを削除します: `sudo apt remove imagenext-batch`、`sudo dnf remove imagenext-batch`、
   `pkg delete imagenext-batch`（Windows とレンタルサーバーではファイルを削除）。
4. 変換した画像 `<root>/imagenext` と、状態を置くディレクトリ `/var/lib/imagenext/<site>` を削除します。
   オリジナルの画像には一切手を加えていません。
