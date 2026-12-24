---
title: "imagenext-server"
description: "オリジナルと次世代版を配信し、最初のリクエストで変換する常駐プログラムです。ローカルのドキュメントルートなら Web サーバーの裏に、オリジンなら CDN との間に置きます。"
---

# imagenext-server

`imagenext-server` は、Web サーバー（nginx・Apache）の裏で動く小さな常駐プログラムです。Web サーバーは画像の
リクエストだけを `imagenext-server` に転送し、`imagenext-server` がブラウザに合わせて WebP 版か JPEG 版を返します。
WebP 版がまだない画像は、最初のリクエストに応答したあとで変換します。cron で一括変換を予約する必要はありません。

AVIF 版も同じ仕組みで作れます（[変換の方針](../guide/policies)）。このマニュアルでは、WebP 版と AVIF 版をまとめて
**次世代版**、元の画像を **オリジナル** と呼びます。次の2つのモードのどちらかで動きます。

| モード | オリジナルの在りか | 置き場所 |
|---|---|---|
| **ローカル** | 同じマシンのドキュメントルート | nginx や Apache の裏 |
| **プロキシ** | 変更できないオリジン（HTTP で取得） | CDN とオリジンの間 |

必ず、TLS・HTTP/2・HTTP/3 を担うもの（Web サーバーか CDN）の **裏** で動きます。

## 構成

### ローカルのモード

![ローカルのモードの構成図](/figures/ja/server/1-01.webp)

1. ブラウザが画像をリクエストします。
2. Web サーバーは画像のリクエストだけを `imagenext-server` に転送します。HTML などはこれまでどおり Web サーバーが返します。
3. `imagenext-server` はリクエストのたびにオリジナルと WebP 版を照合し、新しい WebP 版があればそれを読みます。
4. WebP 版か JPEG 版を、Web サーバーを通して返します。
5. WebP 版がない、またはオリジナルより古ければ、応答のあとで内蔵のワーカーが変換します。cron は要りません。

### プロキシのモード

![プロキシのモードの構成図](/figures/ja/server/2-01.webp)

1. ブラウザが画像をリクエストします。
2. CDN のキャッシュにない画像のリクエストが `imagenext-server` に届きます。
3. `imagenext-server` はオリジンからオリジナルを取得し、一定の時間が過ぎたら更新を確認します。オリジンは変更しません。
4. 取得したオリジナルを手元のキャッシュに写し、WebP 版に変換します。
5. WebP 版か JPEG 版を返し、CDN は `Accept` ごとに分けてキャッシュします。

*青い太枠が image/next、それ以外は既存のものです。*

<a href="/animations/ja/server.html" target="_blank" rel="noopener">アニメーションで見る</a> ・ <small>アイコン：<a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a>（CC BY 4.0）</small>

## メリットとデメリット

**メリット**

- 既存の Web サーバーや CDN の設定をほとんど変えずに、その背後に置けます
- リクエストのたびにオリジナルを照合するので、差し替えた直後から古い次世代版を返しません
- プロキシとして使えば、別のサーバーにあるオリジナルも扱えます

**デメリット**

- 常駐するプログラムを動かせる環境（VPS、専用サーバー、コンテナなど）が必要です
- 画像のリクエストが1段多く経由します
- プロセスの監視や再起動などの運用が増えます

## 向いている場合

- 常駐プログラムは動かせるが、Web サーバーのモジュールは導入できない（または導入したくない）。
- リクエストのたびに鮮度を確かめ、最初のリクエストで変換したい。
- プロキシのモード：サイトのサーバーは変更できない（SaaS のプラットフォーム、管理型の CMS など）が、CDN は設定できる。

複数台でキャッシュを共有する用途には使えません。image/next は1台のサーバーが対象です。

## 必要なもの

| | |
|---|---|
| `imagenext-server` | Linux、FreeBSD、Windows。macOS（arm64）はテスト用で、フォアグラウンドで動かす |
| 前段 | nginx、Apache、または `Accept` で応答を分けられる CDN（[CDN と Vary](../guide/cdn)） |

## 導入

pkg.imagenext.net のリポジトリを一度登録してから（[インストール](../guide/install)）、次のように導入します。

```sh
sudo apt install imagenext-server    # Debian / Ubuntu
sudo dnf install imagenext-server    # RHEL 互換
pkg install imagenext-server         # FreeBSD
```

Windows ではインストールスクリプトを使います。nginx や Apache の裏に置く手順は [はじめかた](./get-started) にあります。

## 詳しい流れ

リクエストのたびにオリジナルを次世代版と照合し、変換は裏で行います。

```d2 imagenext-server の流れ：最初のリクエスト、内蔵のワーカー、次のリクエスト
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "ブラウザ"
w: "Web サーバー\nか CDN"
s: "imagenext-server" {class: inx}
d: "ディスク\n（オリジナル・次世代版・記録）"

"① 最初のリクエスト": {
  b -> w: "GET /img/a.jpg"
  w -> s: "転送"
  s -> d: "オリジナルを stat し\n次世代版（か記録）と照合"
  d -> s: "次世代版なし"
  s -> w: "200 JPEG、Vary: Accept"
  w -> b: "200 JPEG"
}
"② 応答のあと：内蔵のワーカー": {
  s -> d: "オリジナルを読む"
  s -> s: "変換"
  s -> d: "a.jpg.webp を書き込み\n（日時はオリジナル）"
}
"③ 次のリクエスト": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> s: "転送"
  s -> d: "オリジナルを stat し\n次世代版（か記録）と照合"
  d -> s: "一致"
  s -> w: "200 WebP"
  w -> b: "200 WebP"
}
```

*太枠が image/next、それ以外は既存のものです。* *図をクリックすると原寸で開きます。*

## 処理の詳細

画像のリクエストごとに判断します（[HTTP の応答](../reference/http) を参照）。次世代版を返すか、オリジナルを
返します。後者の場合は、応答を送り終えてから内蔵のワーカーが変換します（同時に `jobs` 件）。`GET` と `HEAD` に、
`ETag`・`Last-Modified`・`304`・`Range` 付きで応答します。

次は [はじめかた](./get-started)（ローカルのモード）か、[プロキシとして使う](./proxy) です。
