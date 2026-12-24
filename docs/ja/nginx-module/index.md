---
title: "nginx モジュール"
description: "ngx_imagenext は、リクエストごとに判断して nginx に次世代版を配信させる nginx のモジュールです。変換は同梱の変換プログラムが裏で行います。"
---

# nginx モジュール

`ngx_imagenext` は nginx に足すモジュールです。画像のリクエストのたびに nginx 自身が WebP 版の有無と鮮度を確かめ、
WebP 版か JPEG 版を返します。WebP 版がまだなければ、応答のあとで同梱の変換プログラムが作ります。ファイルを送るのは
nginx 自身なので、HTTP/2・TLS・キャッシュのヘッダーは通常どおり働きます。ほかに導入するものも、常駐させるものもありません。

AVIF 版も同じ仕組みで作れます（[変換の方針](../guide/policies)）。このマニュアルでは、WebP 版と AVIF 版をまとめて
**次世代版**、元の画像を **オリジナル** と呼びます。

## 構成

![nginx モジュールの構成図](/figures/ja/nginx-module/1-01.webp)

1. ブラウザが画像をリクエストします。
2. nginx に足した `ngx_imagenext` が、リクエストのたびにオリジナルと WebP 版を照合し、新しい WebP 版があればそれを読みます。
3. WebP 版か JPEG 版を nginx 自身が返します。HTTP/2・TLS・キャッシュのヘッダーは通常どおり働きます。
4. WebP 版がない、またはオリジナルより古ければ、応答のあとで同梱の `imagenext-convert` をその画像のために起動します。
5. `imagenext-convert` がオリジナルを読み、WebP 版を書きます。オリジナルを差し替えても、古い WebP 版は返しません。

*青い太枠が image/next、それ以外は既存のものです。*

<a href="/animations/ja/nginx-module.html" target="_blank" rel="noopener">アニメーションで見る</a> ・ <small>アイコン：<a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a>（CC BY 4.0）</small>

## メリットとデメリット

**メリット**

- Web サーバー自身が判断するため、経由する段がなく最も速く配信できます
- リクエストのたびにオリジナルを照合するので、差し替えた直後から古い次世代版を返しません
- ほかに導入・常駐させるものがありません。変換プログラムはパッケージに同梱で、必要なときだけ動きます

**デメリット**

- パッケージとモジュールの導入に、サーバーの管理者権限が必要です
- Web サーバーの版に合ったモジュールが必要です
- 消えたオリジナルの次世代版はディスクに残ります（配信はされません）。削除するには [imagenext-batch](../batch/) を使います

## 向いている場合

- サーバーを管理していて、パッケージを導入できる。
- リクエストのたびに鮮度を確かめ、最初のリクエストで変換し、ファイルの送信は Web サーバー自身に任せたい。

## 必要なもの

| | |
|---|---|
| nginx | 対応する各ディストリビューションの最新版（[サポート方針](../project/support)） |
| パッケージ | `nginx-module-imagenext` / `libnginx-mod-http-imagenext`。ディストリの nginx の版に合わせて作る（変換プログラムを同梱）。FreeBSD は nginx の版ごとのアーカイブ（[インストール](../guide/install#パッケージの一覧)）。macOS・Windows 用はない |
| 権限 | nginx のユーザーがキャッシュと状態のディレクトリを所有すること（起動時にマスタープロセスが作ります） |

## 導入

pkg.imagenext.net のリポジトリを一度登録してから（[インストール](../guide/install)）、次のように導入します。

```sh
sudo dnf install nginx-module-imagenext        # RHEL 互換
sudo apt install libnginx-mod-http-imagenext   # Debian / Ubuntu
```

モジュールの読み込みはパッケージが設定します。`server` に `imagenext { }` ブロックを書いて有効にします。FreeBSD では nginx の版ごとのアーカイブを使います。どちらも手順は [はじめかた](./get-started) にあります。

## 詳しい流れ

リクエストのたびにオリジナルを次世代版（か記録）と照合します。次世代版がなければオリジナルを返し、
そのあと同梱の変換プログラムをその画像のために起動します。

```d2 モジュールの流れ：最初のリクエスト、変換、次のリクエスト、オリジナルの差し替え
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
shape: sequence_diagram
# Larger text: the diagram is shown much narrower than it is drawn.
**.style.font-size: 24
(** -> **)[*].style.font-size: 24
**.(** -> **)[*].style.font-size: 24

b: "ブラウザ"
m: "nginx\n＋ ngx_imagenext" {class: inx}
d: "ディスク\n（オリジナル・次世代版・記録）"
x: "imagenext-convert\n（同梱）" {class: inx}

"① 最初のリクエスト": {
  b -> m: "GET /img/a.jpg"
  m -> d: "オリジナルを stat し\n次世代版（か記録）と照合"
  d -> m: "次世代版なし"
  m -> b: "200 JPEG、Vary: Accept"
}
"② 応答のあと": {
  m -> x: "a.jpg のために起動"
  x -> d: "オリジナルを読む"
  x -> x: "変換"
  x -> d: "a.jpg.webp を書き込み\n（日時はオリジナル）"
}
"③ 次のリクエスト": {
  b -> m: "GET /img/a.jpg\nAccept: image/webp"
  m -> d: "オリジナルを stat し\n次世代版（か記録）と照合"
  d -> m: "一致"
  m -> b: "200 WebP"
}
"④ オリジナルを差し替えたあと：古い次世代版は返さない": {
  b -> m: "GET /img/a.jpg"
  m -> d: "オリジナルを stat し\n次世代版（か記録）と照合"
  d -> m: "不一致"
  m -> b: "200 JPEG"
  m -> x: "a.jpg のために起動"
}
```

*太枠が image/next、それ以外は既存のものです。* *図をクリックすると原寸で開きます。*

次は [はじめかた](./get-started) です。
