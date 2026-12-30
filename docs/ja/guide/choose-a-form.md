---
title: 導入形態の選び方
description: ホスティングで導入・設定できる範囲に応じて image/next のどの形態を使うかと、形態ごとの違いです。
---

# 導入形態の選び方

どの形態も、同じキャッシュから同じ次世代版を配信します。違うのは **誰が判断し、誰が配信し、誰が変換するか** で、
そのためにホスティングに求めるものも変わります。

::: warning 利用を推奨しないサイト
image/next は、1台のサーバーで動く小規模サイト向けです。大規模なサーバーと、不特定多数のユーザーが画像をアップロードできる
サイトでは、どの形態も利用を推奨しません。[セキュリティに関する注意](../operations/security-notes) を参照してください。
:::

::: tip まず試す
Linux・FreeBSD・macOS なら、インストールスクリプトで root 権限なしに `imagenext-batch` を導入し、`--root` で画像のディレクトリを既定の設定のまま変換できます（次世代版は `./public/imagenext` に書き、オリジナルは変更しません）。

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://pkg.imagenext.net/install.sh | sh -s -- imagenext-batch
imagenext-batch run --root ./public
```

サイトに導入するときは、下から形態を選んでください。どの形態も、概要と「はじめかた」のページから始まります。パッケージは [インストール](./install) を参照してください。
:::

*図の太枠が image/next、それ以外は既存のものです。図をクリックすると原寸で開きます。*

### [監視サービス](../watch/)

Web サーバーは次世代版のファイルがあるかどうかだけで判断します。`imagenext-watch` はサービスとして動き、オリジナルの変更の通知を受けて、数秒後に次世代版を作ります。

```d2 監視サービスの構成：Web サーバーがオリジナルか次世代版を返し、imagenext-watch がオリジナルの変化に合わせて次世代版を作る
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "対応ブラウザ\n（WebP・AVIF）" {shape: person}
old: "非対応ブラウザ" {shape: person}
web: "nginx・Apache・IIS\n（標準機能で分岐）"
disk: "ドキュメントルート" {
  orig: "オリジナル\nimg/a.jpg" {shape: page}
  var: "次世代版\nimagenext/img/a.jpg.webp" {shape: page}
}
up: "アップロード・デプロイ" {shape: oval}
watch: "imagenext-watch\n（サービス）" {class: inx}

new -> web: "リクエスト"
old -> web: "リクエスト"
web -> disk.var: "対応ブラウザには\n次世代版を返す"
web -> disk.orig: "非対応ブラウザと\n次世代版がない画像は\nオリジナルを返す"
up -> disk.orig: "追加・差し替え・削除"
disk.orig -> watch: "変更の通知、\n読む"
watch -> disk.var: "数秒後に変換して\n書き込む"
```

**メリット**

- 追加・差し替えた画像が数秒で次世代版になります。デプロイのときに追加の作業は要りません
- nginx・Apache・IIS のどれでも使えます
- 配信は Web サーバーだけで行うため、リクエストのたびの処理が増えません

**デメリット**

- サービス（systemd、rc.d、Windows のサービス）を動かせるマシンが必要です
- オリジナルを差し替えたあと数秒は、古い次世代版を返します
- Web サーバーの設定を変更できる必要があります

### [バッチ処理](../batch/)

Web サーバーは次世代版のファイルがあるかどうかだけで判断します。一括変換は、cron やデプロイで定期的にオリジナルから次世代版を作ります。

```d2 バッチ処理の構成：Web サーバーがオリジナルか次世代版を返し、一括変換がオリジナルから次世代版を作る
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "対応ブラウザ\n（WebP・AVIF）" {shape: person}
old: "非対応ブラウザ" {shape: person}
web: "nginx・Apache・IIS\n（標準機能で分岐）"
disk: "ドキュメントルート" {
  orig: "オリジナル\nimg/a.jpg" {shape: page}
  var: "次世代版\nimagenext/img/a.jpg.webp" {shape: page}
}
cron: "cron・デプロイ" {shape: oval}
batch: "imagenext-batch" {class: inx}

new -> web: "リクエスト"
old -> web: "リクエスト"
web -> disk.var: "対応ブラウザには\n次世代版を返す"
web -> disk.orig: "非対応ブラウザと\n次世代版がない画像は\nオリジナルを返す"
cron -> batch: "定期的に起動"
disk.orig -> batch: "読む"
batch -> disk.var: "変換して書き込む"
```

**メリット**

- 常駐するプログラムが要りません。Web サーバーの設定と、一括変換を動かす手段だけで導入できます
- nginx・Apache・IIS のどれでも使えます
- 配信は Web サーバーだけで行うため、リクエストのたびの処理が増えません

**デメリット**

- 一括変換を実行するまで、新しい画像は次世代版になりません
- オリジナルを差し替えても、次の一括変換まで古い次世代版を返します
- Web サーバーの設定を変更できる必要があります

監視サービスとバッチ処理は、同じ規則で同じように配信します。**サービスを動かせるなら監視サービスを、動かせない場所
（レンタルサーバーなど）ではバッチ処理を使ってください。**

### [PHP](../php/)

Apache は画像のリクエストを PHP に渡します。PHP はオリジナルと次世代版を照合して適切な方を返し、次世代版がないか古いときは同梱の一括変換を起動します。

```d2 PHP の構成：Apache が画像のリクエストを PHP に渡し、PHP が次世代版かオリジナルを返して同梱の一括変換を起動する
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "対応ブラウザ\n（WebP・AVIF）" {shape: person}
old: "非対応ブラウザ" {shape: person}
web: "Apache\n（.htaccess）"
disk: "ドキュメントルート" {
  orig: "オリジナル\nimg/a.jpg" {shape: page}
  var: "次世代版\nimagenext/img/a.jpg.webp" {shape: page}
}
php: "imagenext.php" {class: inx}
batch: "imagenext-batch\n（同梱）" {class: inx}

new -> web: "リクエスト"
old -> web: "リクエスト"
web -> php: "画像のリクエストを\nすべて渡す"
php -> disk.var: "対応ブラウザには\n次世代版を返す"
php -> disk.orig: "非対応ブラウザと\n変換中はオリジナルを返す"
php -> batch: "裏で起動"
disk.orig -> batch: "読む"
batch -> disk.var: "変換して書き込む"
```

**メリット**

- .htaccess と PHP だけで動くため、共用のレンタルサーバーにも導入できます
- 新しい画像は、最初のリクエストで変換が始まります
- リクエストのたびにオリジナルを照合するので、差し替えた直後から古い次世代版を返しません

**デメリット**

- Apache（.htaccess）が前提です
- PHP からプログラムを起動できる必要があります
- 画像のリクエストごとに PHP が動くため、レンタルサーバーの PHP の同時実行数の制限に数えられます（`'serve' => 'direct'`
  にすると次世代版は Apache が返しますが、差し替えた画像は cron を待ちます）

### [Web サーバー](../server/)

既存の Web サーバーや CDN の背後に置きます。オリジナルのディレクトリ（プロキシとして使う場合はオリジンのサーバー）とキャッシュのディレクトリを持ち、リクエストのたびにオリジナルを次世代版と照合し、変換は内蔵のワーカーが行います。

```d2 imagenext-server の構成：Web サーバーか CDN の背後に置き、オリジナルからキャッシュへ変換する
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "対応ブラウザ\n（WebP・AVIF）" {shape: person}
old: "非対応ブラウザ" {shape: person}
web: "Web サーバー・CDN"
server: "imagenext-server" {
  class: inx
  serve: "配信" {class: inx}
  worker: "変換ワーカー" {class: inx}
}
orig: "オリジナルのディレクトリ\n（またはオリジンのサーバー）" {
  a: "img/a.jpg" {shape: page}
}
cache: "キャッシュのディレクトリ" {
  var: "img/a.jpg.webp" {shape: page}
}
rec: "記録\n（状態のディレクトリ）" {shape: cylinder}

new -> web: "リクエスト"
old -> web: "リクエスト"
web -> server.serve: "画像のリクエストを転送"
server.serve -> cache.var: "対応ブラウザには\n次世代版を返す"
server.serve -> orig.a: "非対応ブラウザと\n次世代版がない画像は\nオリジナルを返す"
server.serve -> server.worker: "次世代版がなければ\n応答のあとに変換"
orig.a -> server.worker: "読む"
server.worker -> cache.var: "変換して\n次世代版を書き込む"
server.worker -> rec: "記録を書き込む"
```

**メリット**

- 既存の Web サーバーや CDN の設定をほとんど変えずに、その背後に置けます
- リクエストのたびにオリジナルを照合するので、差し替えた直後から古い次世代版を返しません
- プロキシとして使えば、別のサーバーにあるオリジナルも扱えます

**デメリット**

- 常駐するプログラムを動かせる環境（VPS、専用サーバー、コンテナなど）が必要です
- 画像のリクエストが1段多く経由します
- プロセスの監視や再起動などの運用が増えます

### [Apache モジュール・nginx モジュール](../apache-module/)

Web サーバー自身がリクエストのたびにオリジナルを次世代版と照合します。次世代版がなければオリジナルを返し、応答のあとにパッケージに同梱の変換プログラムをその画像のために起動します。

```d2 モジュールの構成：モジュールが配信を判断し、応答のあとに同梱の imagenext-convert が変換する
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
**.style.font-size: 22
(** -> **)[*].style.font-size: 20

new: "対応ブラウザ\n（WebP・AVIF）" {shape: person}
old: "非対応ブラウザ" {shape: person}
web: "Apache・nginx\n＋ モジュール" {class: inx}
orig: "ドキュメントルート" {
  a: "オリジナル\nimg/a.jpg" {shape: page}
}
cache: "キャッシュのディレクトリ" {
  var: "img/a.jpg.webp" {shape: page}
}
rec: "記録\n（状態のディレクトリ）" {shape: cylinder}
watch: "imagenext-convert\n（同梱・裏で起動）" {class: inx}

new -> web: "リクエスト"
old -> web: "リクエスト"
web -> cache.var: "対応ブラウザには\n次世代版を返す"
web -> orig.a: "非対応ブラウザと\n次世代版がない画像は\nオリジナルを返す"
web -> watch: "次世代版がなければ\n応答のあとに起動"
orig.a -> watch: "読む"
watch -> cache.var: "変換して\n次世代版を書き込む"
watch -> rec: "記録を書き込む"
```

**メリット**

- Web サーバー自身が判断するため、経由する段がなく最も速く配信できます
- リクエストのたびにオリジナルを照合するので、差し替えた直後から古い次世代版を返しません
- ほかに導入・常駐させるものがありません。変換プログラムはパッケージに同梱で、必要なときだけ動きます

**デメリット**

- パッケージとモジュールの導入に、サーバーの管理者権限が必要です
- Web サーバーの版に合ったモジュールが必要です
- 消えたオリジナルの次世代版はディスクに残ります（配信はされません）


## できることから選ぶ

```d2 導入形態の選び方
classes: {
  inx: {style: {stroke-width: 3; bold: true}}
}
grid-rows: 6
grid-columns: 2
grid-gap: 40

q0: "パッケージとサーバーの\nモジュールを導入できる？" {shape: diamond}
a0: "Apache・nginx モジュール" {class: inx}
q1: "Web サーバーか CDN の裏で\n常駐プログラムを動かせる？" {shape: diamond}
a1: "imagenext-server" {class: inx}
q2: "Web サーバーの設定を変更でき、\nサービスを動かせる？" {shape: diamond}
a2: "imagenext-watch\n＋ Web サーバーで分岐" {class: inx}
q3: "プログラムを実行できる\nPHP を使える？" {shape: diamond}
a3: "imagenext-php" {class: inx}
q4: "Web サーバーの設定を変更でき、\nプログラムを定期的に動かせる？" {shape: diamond}
a4: "imagenext-batch\n＋ Web サーバーで分岐" {class: inx}
q5: "別のマシンで変換して\nアップロード"
pad: "" {style.opacity: 0}

q0 -> a0: はい
q0 -> q1: いいえ
q1 -> a1: はい
q1 -> q2: いいえ
q2 -> a2: はい
q2 -> q3: いいえ
q3 -> a3: はい
q3 -> q4: いいえ
q4 -> a4: はい
q4 -> q5: いいえ
```

| 形態 | 必要なもの | 鮮度の確認 | 変換の開始 |
|---|---|---|---|
| [バッチ処理](../batch/) ＋ [nginx](./serve-nginx)・[Apache](./serve-apache)・[IIS](./serve-iis) | Web サーバーの設定と、一括変換を動かす手段（cron、デプロイ、または [自作の CGI と Web cron](../batch/cgi)） | 一括変換のたび | 一括変換のたび |
| [PHP](../php/) | `.htaccess` と PHP | リクエストのたび（`'serve' => 'direct'` では cron のたび） | 最初のリクエスト |
| [監視サービス](../watch/) ＋ [nginx](./serve-nginx)・[Apache](./serve-apache)・[IIS](./serve-iis) | Web サーバーの設定と、サービス（systemd、rc.d、Windows） | 変更の数秒後 | 変更の数秒後 |
| [Apache モジュール](../apache-module/) / [nginx モジュール](../nginx-module/) | パッケージとサーバーのモジュール | リクエストのたび | 最初のリクエスト |
| [Web サーバー](../server/)（imagenext-server） | Web サーバーの裏、または CDN とオリジンの間の常駐プログラム | リクエストのたび | 最初のリクエスト |

**鮮度の確認** は、オリジナルを差し替えたあと、古い次世代版を返さなくなるまでの早さです。監視サービスとバッチ処理では、
次世代版のファイルがある限り Web サーバーはそれを返します。監視サービスは変更の数秒後に置き換えます。バッチ処理では、
画像をデプロイした直後に一括変換を実行してください。

## プラットフォーム

| | Linux x86_64 / aarch64 | FreeBSD amd64 / arm64 | macOS arm64（テスト用） | Windows x64 |
|---|:---:|:---:|:---:|:---:|
| `imagenext-batch` | ✓ | ✓ | ✓ | ✓ |
| `imagenext-php` | ✓ | ✓ | | |
| `imagenext-watch` | ✓ | ✓ | ✓ | ✓ |
| Apache モジュール | ✓ | ✓ | | |
| nginx モジュール | ✓ | アーカイブ | | |
| `imagenext-server` | ✓ | ✓ | ✓ | ✓ |

✓ はどれもその OS のパッケージマネージャーで導入できます。監視サービスと Web サーバーは Linux・FreeBSD・Windows で
サービスとして動きます（Linux と FreeBSD のパッケージはサービスを含みます）。macOS は開発とテストのためのもので、
プログラムはフォアグラウンドで動かします。本番環境としてはサポートしません。
配布のチャネルと対応する版は [インストール](./install)、動作を確認している版は [サポート方針](../project/support) を参照してください。

## どれも使えない場合

ホスティングでプログラムを一切実行できない場合は、別のマシンで変換して次世代版をアップロードします：
[別のマシンで変換する](../batch/offline)

## 形態の乗り換え

どの形態も同じ [設定](../reference/configuration) を受け付け、[キャッシュの構成](../reference/cache-layout)
を共有します。バッチ処理から監視サービスへは、サービスを登録するだけで移れます。どちらも `<root>/imagenext` と同じ状態のディレクトリを
使います。バッチ処理から始めて、あとでモジュールに乗り換えても、変換し直す必要はありません。モジュールの `cache_dir` を
バッチ処理のキャッシュのディレクトリに向けるか、ディレクトリを移してください。状態のディレクトリ
（Linux では `/var/lib/imagenext/<site>/state`）は、はじめから同じです。写すのはファイルではなく
値です。形態ごとに設定の書き方と既定値が異なります。
