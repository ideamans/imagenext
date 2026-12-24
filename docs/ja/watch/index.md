---
title: "imagenext-watch"
description: "imagenext-watch は、サイトの画像が変わった数秒後に WebP と AVIF に変換するサービスです。それを配信する nginx・Apache・IIS の設定も出力します。"
---

# imagenext-watch

Apache や nginx には、ブラウザの対応状況を見て、同じ画像の JPEG 版と WebP 版を返し分ける標準の機能があります。
WebP 版がない画像には、JPEG 版を返すこともできます。

`imagenext-watch` は、この機能を使ってサイトの画像を WebP にします。サービスとして動き、ドキュメントルートを監視します。
画像を追加・差し替えると数秒後に WebP 版ができ、画像を削除するとその WebP 版も削除します。Web サーバーの設定も
`imagenext-watch` が出力します。HTML も画像の URL も変えずに、画像が自動で WebP で配信されるようになります。
モジュールも cron も要りません。

AVIF 版も同じ仕組みで作れます（[変換の方針](../guide/policies)）。このマニュアルでは、WebP 版と AVIF 版をまとめて
**次世代版**、元の画像を **オリジナル** と呼びます。

## 構成

![監視サービスの構成図](/figures/ja/watch/1-01.webp)

1. ブラウザが画像をリクエストします。
2. Web サーバーは、その画像の WebP 版があり、ブラウザが WebP に対応していれば WebP 版を読みます。
3. WebP 版か JPEG 版を返します。ここまでは Web サーバーの標準の機能で、image/next は関わりません。
4. 利用者・デプロイ・CMS がオリジナルを追加・差し替え・削除すると、OS が `imagenext-watch` に通知します。
5. `imagenext-watch` は数秒後にオリジナルを読み、同じ並びのツリーに WebP 版を書きます。削除した画像の WebP 版は削除します。1日に1回、ツリー全体も確かめます（**棚卸し**）。
6. Web サーバーの設定（nginx・Apache の `.htaccess`・IIS）も `imagenext-watch` が出力します。最初に1回組み込めば済みます。

*青い太枠が image/next、それ以外は既存のものです。*

<a href="/animations/ja/watch.html" target="_blank" rel="noopener">アニメーションで見る</a> ・ <small>アイコン：<a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a>（CC BY 4.0）</small>

## メリットとデメリット

**メリット**

- 追加・差し替えた画像が、定期的な実行を待たずに数秒で次世代版になります
- nginx・Apache・IIS のどれでも使えます
- 配信は Web サーバーだけで行うため、リクエストのたびの処理が増えません
- cron の設定が要りません。サービスが変更のあとに変換し、棚卸しも自分で行います

**デメリット**

- サービスを動かせるマシン（systemd、rc.d、または Windows のサービス）が必要です
- オリジナルを差し替えてから数秒間は、古い次世代版を返します
- Web サーバーの設定を変更できる必要があります

## 監視サービスとバッチ処理

どちらも配信のしかたは同じで、Web サーバー自身の規則が `<root>/imagenext/` の下の次世代版を配信します。違うのは、
変換を何が動かすかです。

| | imagenext-watch | [imagenext-batch](../batch/) |
|---|---|---|
| 動かし方 | サービス | cron、デプロイのフック、または [自作の CGI と Web cron](../batch/cgi) |
| 追加・差し替えた画像 | 数秒後に変換 | 次の実行で変換 |
| 設定 | 必ず `/etc/imagenext/watch.toml` | 設定ファイル、または `--root` だけ |
| 向いている環境 | VPS、専用サーバー、Windows Server | 常駐プログラムを許さないレンタルサーバーでも使える |

**サービスを動かせるなら imagenext-watch を、動かせないなら imagenext-batch を使ってください**（レンタルサーバーなど）。
どちらも単独で動きます。同じサイトに両方を導入すると、状態のディレクトリを共有します。`imagenext-watch` が動いている間、
`imagenext-batch` の `run` はすぐに終了コード `3` で終わります。そもそも不要です。

リクエストのたびに鮮度を確かめたい場合は、[Apache モジュール](../apache-module/)、
[nginx モジュール](../nginx-module/)、[Web サーバー](../server/) を使ってください。

## できること

| 変化 | `imagenext-watch` が行うこと |
|---|---|
| 画像を追加・差し替えた | `settle` の間変化がなくなるのを待ってから変換する |
| 画像を削除した | 次世代版・印・記録を削除する |
| ディレクトリを移動・名前変更した | 新しいパスを走査し、古いパスの分を削除する |
| 一度に大量の変更があった（デプロイ） | 1件ずつではなく、棚卸しとして処理する |
| 通知を取りこぼした | すぐに棚卸しを行う |
| `inventory` の予定の時刻と、起動したとき | 棚卸しを行う。足りないものを変換し、余ったものを削除する |

| コマンド | |
|---|---|
| （コマンドなし） | 監視をフォアグラウンドで動かす。サービスが動かすのはこれ |
| `gen nginx` / `gen htaccess` / `gen iis` | 配信のための設定を出力する |
| `service install` / `service uninstall` | サービスを登録・削除する（アーカイブと Windows。パッケージはサービスを含む） |
| `check`・`status` | 設定の確認、件数の表示 |

すべてのコマンドは [コマンド](./cli) を参照してください。

## 必要なもの

| | |
|---|---|
| プラットフォーム | Linux x86_64 / aarch64、FreeBSD amd64 / arm64、Windows x64。いずれもサービスとして動く。macOS arm64 はテスト用で、フォアグラウンドで動かす |
| 変更の通知 | inotify（Linux）、kqueue（FreeBSD。ディレクトリだけ。[詳細](./operations#freebsd-directories-only)）、FSEvents（macOS）、ReadDirectoryChangesW（Windows） |
| サービス | systemd と rc.d はパッケージが無効の状態で入れる。Windows は `service install` で登録する（[OS ごとの場所](../reference/configuration#per-operating-system)） |
| ディスク | オリジナルとキャッシュをローカルのファイルシステムに置く。次世代版は通常オリジナルの 25〜50% |

## 導入

pkg.imagenext.net のリポジトリを一度登録してから（[インストール](../guide/install)）、次のように導入します。

```sh
sudo apt install imagenext-watch    # Debian / Ubuntu
sudo dnf install imagenext-watch    # RHEL 互換
pkg install imagenext-watch         # FreeBSD
```

Windows ではインストールスクリプトを使います。`watch.toml` の書き方、Web サーバーの規則、サービスの起動は [はじめかた](./get-started) にあります。

## 詳しい流れ

Web サーバーは次世代版のファイルがあるかどうかだけで判断し、次世代版はオリジナルが変わったときに `imagenext-watch` が作ります。

```d2 監視サービスの流れ：画像のアップロード、imagenext-watch による変換、次のリクエスト
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "ブラウザ"
w: "Web サーバー"
d: "ディスク\n（オリジナル・\n次世代版）"
x: "imagenext-watch" {class: inx}
u: "アップロード\n・デプロイ"

"① 新しい画像が届く": {
  u -> d: "img/a.jpg を書き込み"
  d -> x: "変更の通知"
}
"② 変換する前のリクエスト": {
  b -> w: "GET /img/a.jpg"
  w -> d: "a.jpg.webp はある？"
  d -> w: "ない"
  w -> b: "200 JPEG（オリジナル）"
}
"③ 数秒後": {
  x -> d: "オリジナルを読む"
  x -> x: "変換"
  x -> d: "a.jpg.webp を書き込み"
}
"④ 次のリクエスト": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> d: "a.jpg.webp はある？"
  d -> w: "ある"
  w -> b: "200 WebP\nVary: Accept"
}
```

*太枠が image/next、それ以外は既存のものです。* *図をクリックすると原寸で開きます。*

次は [はじめかた](./get-started) です。
