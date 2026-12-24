---
title: 状況と予定
description: image/next が今提供しているもの、対応するプラットフォーム、これからの予定です。
---

# 状況と予定

6つの形態はすべて、パッケージとしてリリースしています。版は全パッケージで1つです（image/next 1.0.2 なら `imagenext-batch 1.0.2` など）。
各パッケージの版は [pkg.imagenext.net](https://pkg.imagenext.net/) で確認できます。

## 現在

| 形態 | パッケージ | プラットフォーム |
|---|---|---|
| [バッチ処理](../batch/) | `imagenext-batch` | Linux（apt・dnf）、FreeBSD（pkg）、Windows（インストールスクリプト）、macOS（アーカイブ。試用・開発向け） |
| [PHP](../php/) | `imagenext-php`（zip） | PHP 7.4 以降が動くレンタルサーバー（Linux の x86-64・ARM64、FreeBSD） |
| [監視サービス](../watch/) | `imagenext-watch` | Linux、FreeBSD、Windows |
| [Apache モジュール](../apache-module/) | `mod_imagenext` | Debian 12・13、Ubuntu 22.04・24.04、RHEL 互換 8・9・10、Amazon Linux 2023、FreeBSD |
| [nginx モジュール](../nginx-module/) | `ngx_imagenext` | 同じディストリビューション（それぞれの nginx に合わせてビルド） |
| [Web サーバー](../server/) | `imagenext-server` | Linux、FreeBSD、Windows |

キャッシュを共有するパッケージどうしは、リリースではなくキャッシュの構成で互換性を判断します。[アップグレード](../operations/upgrades)を参照してください。

## 予定

| | |
|---|---|
| Windows のカタログ | winget・Chocolatey・Scoop のパッケージ（それまではインストールスクリプト） |
| FreeBSD 14 | FreeBSD 14 でビルドしたパッケージ（現在は 15 が必要） |
| ディストリビューションへの収録 | Debian・Fedora / EPEL・FreeBSD ports への収録と、ソースからの再現可能なビルド |

どのパッケージも単独で動き、組み合わせると機能が増えます（たとえば、モジュールと一緒に `imagenext-batch` を導入すると、
アクセスの前に変換できます）。検討中の案として、キャッシュを規則に沿って掃除する `imagenext-cleaner`（消えたオリジナルの
次世代版や、しばらくリクエストのない画像を削除する）があります。
