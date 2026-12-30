# image/next

**すべての小規模サイトを次世代画像に。**

[English](README.en.md)

image/next は、Web サイトの JPEG・PNG・GIF を WebP・AVIF に自動で変換して配信するオープンソースのツールセットです。
HTML も画像の URL も変える必要はありません。WebP・AVIF を表示できないブラウザには、リクエストヘッダー `Accept` を
見て従来のフォーマットのまま返します。レンタルサーバーから VPS まで、サーバーに合わせた 6 つの形態から 1 つを選んで
導入します。

- ドキュメント: [www.imagenext.net/ja/](https://www.imagenext.net/ja/)（[English](https://www.imagenext.net/en/)）
- パッケージ: [pkg.imagenext.net](https://pkg.imagenext.net/)（apt・dnf・FreeBSD pkg・Windows・インストールスクリプト）

> [!WARNING]
> **大規模なサーバーと、不特定多数のユーザーが画像をアップロードできるサイト（SNS、掲示板、画像の共有サービスなど）での
> 利用は推奨しません。** 詳しくは[セキュリティに関する注意](https://www.imagenext.net/ja/operations/security-notes)を
> お読みください。

## 6 つの形態

| 形態 | パッケージ | 向いている環境 |
|---|---|---|
| バッチ処理 | `imagenext-batch` | cron やデプロイの処理から一括変換。レンタルサーバーでも使える |
| PHP | `imagenext-php` | `.htaccess` と PHP が使える Apache のレンタルサーバー |
| 監視サービス | `imagenext-watch` | 常駐サービスを動かせるサーバー。画像の追加・差し替えを数秒で反映 |
| Apache モジュール | `libapache2-mod-imagenext`・`mod_imagenext` | apt・dnf で導入した Apache 2.4 |
| nginx モジュール | `libnginx-mod-http-imagenext`・`nginx-module-imagenext` | ディストリビューションの nginx |
| Web サーバー | `imagenext-server` | 既存の Web サーバーの裏、または CDN とオリジンの間 |

画像を変換するコアは共通で、どの形態も同じ設定項目を、それぞれのサーバーの書き方（TOML、Apache のディレクティブ、
nginx のブロック、PHP の配列）で受け取ります。詳しくは[設定](https://www.imagenext.net/ja/reference/configuration)を
見てください。

## ライブラリ

| クレート | 内容 |
|---|---|
| [`imagenext-codec`](crates/imagenext-codec) | JPEG・PNG・GIF から WebP・AVIF への変換 |
| [`imagenext-core`](crates/imagenext-core) | 設定、キャッシュの構成、記録（任意）、配信の判断、変換の枠 |
| [`imagenext-worker`](crates/imagenext-worker) | 変換（応答のあとの変換を含む）、採用、一括変換、リセット |

image/next は、1 台のサーバーとローカルのファイルシステムで動く小規模サイトを対象にしています。

## 署名鍵

pkg.imagenext.net のリポジトリとパッケージは、次の鍵で署名しています。

| 鍵 | フィンガープリント |
|---|---|
| OpenPGP（[`imagenext.asc`](https://pkg.imagenext.net/imagenext.asc)、期限 2028-12-19） | `0038 487C AFB5 3C19 5CBE 25E9 3B9B 88E0 90BF 00CE` |
| FreeBSD pkg（[`imagenext.pub`](https://pkg.imagenext.net/freebsd/imagenext.pub)、DER 形式の公開鍵の SHA-256） | `46fc834be8c3452b9fd35bec4087fc7f9bc8aa53297baa3ce421f69988f43d38` |

## ライセンス

MIT です。[LICENSE](LICENSE) を見てください。コントリビュートには CLA への同意が必要です。
[CONTRIBUTING.md](CONTRIBUTING.md) を見てください。

開発: [アイデアマンズ株式会社](https://www.ideamans.com/)
