---
title: "imagenext-batch"
description: "imagenext-batch は、サイトの画像を WebP と AVIF に変換し、それを配信する nginx・Apache・IIS の設定を生成します。"
---

# imagenext-batch

Apache や nginx には、ブラウザの対応状況を見て、同じ画像の JPEG 版と WebP 版を返し分ける標準の機能があります。
WebP 版がない画像には、JPEG 版を返すこともできます。

`imagenext-batch` は、この機能を使ってサイトの画像を WebP にします。サイトの画像すべての WebP 版を定期的な一括変換で作り、
ツリーとして最新に保ちます。Web サーバーの設定も `imagenext-batch` が出力します。HTML も画像の URL も変えずに、
画像が自動で WebP で配信されるようになります。モジュールも常駐プログラムも要りません。

AVIF 版も同じ仕組みで作れます（[変換の方針](../guide/policies)）。このマニュアルでは、WebP 版と AVIF 版をまとめて
**次世代版**、元の画像を **オリジナル** と呼びます。

## 構成

![バッチ処理の構成図](/figures/ja/batch/1-01.webp)

1. ブラウザが画像をリクエストします。
2. Web サーバーは、その画像の WebP 版があり、ブラウザが WebP に対応していれば WebP 版を読みます。
3. WebP 版か JPEG 版を返します。ここまでは Web サーバーの標準の機能で、image/next は関わりません。
4. cron などが `imagenext-batch` を定期的に起動します。
5. `imagenext-batch` はオリジナルを読み、同じ並びの WebP 版のツリーを書きます。追加・差し替えた画像は次の実行で変換し、消えた画像の WebP 版は削除します。
6. Web サーバーの設定（nginx・Apache の `.htaccess`・IIS）も `imagenext-batch` が出力します。最初に1回組み込めば済みます。

*青い太枠が image/next、それ以外は既存のものです。*

<a href="/animations/ja/batch.html" target="_blank" rel="noopener">アニメーションで見る</a> ・ <small>アイコン：<a href="https://www.streamlinehq.com/" target="_blank" rel="noopener">Streamline</a>（CC BY 4.0）</small>

## メリットとデメリット

**メリット**

- 常駐するプログラムが要りません。Web サーバーの設定と、一括変換を動かす手段だけで導入できます
- nginx・Apache・IIS のどれでも使えます
- 配信は Web サーバーだけで行うため、リクエストのたびの処理が増えません

**デメリット**

- 一括変換を実行するまで、新しい画像は次世代版になりません
- オリジナルを差し替えても、次の一括変換まで古い次世代版を返します
- Web サーバーの設定を変更できる必要があります

## 向いている場合

- nginx・Apache（`.htaccess` で足ります）・IIS の設定を変更できる。
- デプロイのあとと定期的に一括変換を実行できる。cron、デプロイのスクリプト、cron がなければ
  [自作の CGI を Web cron サービスから呼ぶ方法](./cgi) があります。
- **鮮度の確認は一括変換のたび** でよい。オリジナルを差し替えたあと、次の実行までは Web サーバーが古い次世代版を配信し
  続けます。

**サービスを動かせるなら、代わりに [imagenext-watch](../watch/) を使ってください。** 配信のしかたも規則も同じで、
追加・差し替えた画像を数秒後に変換します。バッチ処理は、レンタルサーバーのようにサービスを動かせない場所のためのものです。
リクエストのたびに鮮度を確かめたい場合は、[Apache モジュール](../apache-module/)、
[nginx モジュール](../nginx-module/)、[Web サーバー](../server/) を使ってください。PHP が使えるレンタル
サーバーでは、必要に応じて変換する [PHP](../php/) が使えます。

## できること

| コマンド | |
|---|---|
| `run` | 必要なものを変換し、消えたオリジナルの次世代版を削除する |
| `gen nginx` / `gen htaccess` / `gen iis` | 配信のための設定を出力する |
| `check`・`status`・`explain` | 設定の確認、件数の表示、判断の表示 |
| `reset` | 自分が書いたものをすべて削除する |

PHP はこれを同梱し、モジュールは同じコードから作った変換プログラムを同梱します。それらと一緒に導入すると、アクセスの前の
変換や状態の確認ができるようになります。すべてのコマンドは [コマンド](./cli) を参照してください。

## 必要なもの

| | |
|---|---|
| プラットフォーム | Linux x86_64 / aarch64、FreeBSD amd64 / arm64、Windows x64。macOS arm64 はテスト用 |
| ディスク | ローカルのファイルシステムにキャッシュを置く。通常はオリジナルの 25〜50% |

## 導入

pkg.imagenext.net のリポジトリを一度登録してから、パッケージで導入します（[インストール](../guide/install)）。root 権限なしですぐに試すなら、インストールスクリプトで導入して、画像のディレクトリを変換します。

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch
imagenext-batch run --root ./public
```

`--root` だけを指定すると、既定の設定でそのディレクトリを変換し、次世代版を `./public/imagenext` に書きます。オリジナルは変更しません。導入先が `PATH` にないときは、スクリプトがそう表示します。サイトへの導入の手順は [はじめかた](./get-started) です。

## 詳しい流れ

Web サーバーは次世代版のファイルがあるかどうかだけで判断し、次世代版は一括変換が作ります。

```d2 バッチ処理の流れ：変換前のリクエスト、一括変換、次のリクエスト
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
d: "ディスク\n（オリジナル・次世代版）"
x: "imagenext-batch" {class: inx}
c: "cron・デプロイ"

"① 変換する前のリクエスト": {
  b -> w: "GET /img/a.jpg"
  w -> d: "a.jpg.webp はある？"
  d -> w: "ない"
  w -> b: "200 JPEG（オリジナル）"
}
"② 一括変換が動く": {
  c -> x: "run"
  x -> d: "オリジナルを読む"
  x -> x: "変換"
  x -> d: "a.jpg.webp を書き込み"
}
"③ 次のリクエスト": {
  b -> w: "GET /img/a.jpg\nAccept: image/webp"
  w -> d: "a.jpg.webp はある？"
  d -> w: "ある"
  w -> b: "200 WebP\nVary: Accept"
}
```

*太枠が image/next、それ以外は既存のものです。* *図をクリックすると原寸で開きます。*

次は [はじめかた](./get-started) です。
