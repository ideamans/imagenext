---
title: 更新とリセット
description: 更新したとき、変換の設定を変えたときに起きることと、キャッシュのリセット方法です。
---

# 更新とリセット

## image/next の更新

導入に使ったパッケージマネージャーで更新します（[インストール](../guide/install#更新)）。
既存の次世代版は、ふつうは更新しても有効なままです。キャッシュの構成を変えるリリースや、変換の結果を変える設定を
加えるリリースでは、リリースノートにその旨を書きます。
その場合は `imagenext-batch check` がリセットの必要を知らせます。imagenext-watch、imagenext-server、PHP、
モジュールの変換プログラムは、自分でリセットして変換し直します。`imagenext-batch` では `reset` のあと `run` を実行します。

エンコーダ（libwebp、libavif、aom）を更新しても、既存の次世代版は変換し直されません。符号化し直したい場合は
リセットしてください。

## 自動で更新する {#automatic-updates}

image/next の更新には、セキュリティの修正を含むことがあります。OS の自動更新の仕組みで、image/next も自動で
更新できます。どの形態も、更新したあとに人の手を要りません。

| 形態 | 更新したときの動き |
|---|---|
| バッチ処理 | 次の実行から新しい版 |
| 監視サービス・Web サーバー | パッケージがサービスを再起動する（止めてあるサービスは起動しない） |
| Apache モジュール | 変換プログラムは次の変換から新しい版。モジュールは、パッケージが Apache を graceful に再読み込みする |
| nginx モジュール | 変換プログラムは次の変換から新しい版。モジュールは、パッケージが nginx のオンラインアップグレードで読み込み直す |
| PHP | 対象外（zip を置き換える。[PHP の更新](../php/operations#更新)） |

モジュールの再読み込みは、Web サーバーが動いていて設定の検査に通るときだけ行います。通らないときは何もせず、
前の版のまま動き続けます（警告はパッケージマネージャーのログに残ります）。

### Debian・Ubuntu（unattended-upgrades）

unattended-upgrades は、既定ではディストリビューションのセキュリティ更新しか入れません。image/next のリポジトリを
加えます。

```sh
sudo apt install unattended-upgrades
echo 'Unattended-Upgrade::Origins-Pattern { "origin=image/next"; };' |
  sudo tee /etc/apt/apt.conf.d/51imagenext-unattended-upgrades > /dev/null
sudo unattended-upgrade --dry-run --debug 2>&1 | grep -i imagenext   # 対象になったか確かめる
```

apt のリポジトリには「セキュリティ更新だけ」の区別がないため、image/next のすべての更新が入ります。

### RHEL 互換（dnf-automatic）

```sh
sudo dnf install dnf-automatic
# /etc/dnf/automatic.conf の [commands] で apply_updates = yes にする
sudo systemctl enable --now dnf-automatic.timer
```

image/next のリポジトリはセキュリティの修正を `updateinfo` で示すので、`upgrade_type = security` でも、
`dnf upgrade --security` でも、image/next のセキュリティ更新が入ります（`dnf updateinfo list` で確かめられます）。
`upgrade_type = default` では、すべての更新が入ります。

### FreeBSD

FreeBSD の `pkg` には自動更新の仕組みがありません。cron などで `pkg upgrade -y` を実行する場合は、続けて
`service imagenext_watch restart`（監視サービス）や `service apache24 graceful`（Apache モジュール）を実行してください。
FreeBSD のパッケージは、更新しても自分ではサービスを再起動しません。

### nginx を更新するとき

nginx モジュールは、作った nginx の版でしか読み込めません。ディストリビューションが nginx の版を上げた更新は、
対応するモジュールを公開するまで保留されます（[nginx モジュールの運用](../nginx-module/operations#再読み込みと更新)）。
同じ版のままのセキュリティ修正は保留されません。

## キャッシュを共有する

パッケージは版もリリースも別々なので、1つのキャッシュを共有するパッケージ（モジュールと `imagenext-batch` など）は
たいてい版が異なります。揃える必要があるのは**キャッシュの構成**、つまり次世代版・印・記録の名前と書き方です。
その版は `<state_dir>/settings` と、各パッケージの `version` に表示されます。

- キャッシュの構成の版が同じなら、パッケージの版にかかわらず一緒に動きます。
- 構成はめったに変えず、変えるときはリリースノートにその旨を書きます。パッケージが自分でキャッシュを移行することは
  ありません。`imagenext-batch reset` を実行したときに、新しい構成で書き直されます。
- 知らない構成のキャッシュを見つけたパッケージは、オリジナルを配信して変換せず、`cache.layout` をログに書きます。
  誤ったものを配信することはありません。その構成を知っている版に更新してください。
- `imagenext-batch check` は、キャッシュの構成の版と、実行したパッケージの構成の版を表示します。

`imagenext-batch` でモジュールのキャッシュを扱う（`run`・`status`・`explain`・`reset`）には、モジュールが書いた
設定を渡します（[設定が変換プログラムに届くまで](../reference/configuration#設定が変換プログラムに届くまで)）。

```sh
imagenext-batch run --config /var/lib/imagenext/var-www-html/state/effective.toml
```

そのほかの組み合わせも、可能な限り互換性を保ちます。

## 変換の設定を変える

変換の設定（`policy`・`min_saving`・`extensions`・`icc`、`threads` を除く `webp`・`avif`）と上限
（`max_pixels`・`max_frames`・`min_size`・`max_size`・`compare_inode`）は結果を変えます
（[リセットが必要な設定](../reference/configuration#リセットが必要な設定)）。image/next はこれらのハッシュを
`<state_dir>/settings` に保存しており、変更すると次のように知らせます。

```text
$ imagenext-batch check
warning: the cache was built with other conversion settings; run `imagenext-batch reset`
```

リセットするまでは、既存の次世代版を配信し続けます（画像としては正しいためです）。
`imagenext-watch` は待ちません。変わった設定で起動すると `config.stale` を記録し、自分でキャッシュをリセットして、最初の棚卸しで
変換し直します（[運用](../watch/operations#設定を変えたら)）。
imagenext-server、モジュールの変換プログラム、PHP（`imagenext.php` と同梱の変換プログラム）も、自分でリセットして変換し直します。

## リセット

```sh
imagenext-batch reset          # 削除するものを示して確認を求める
imagenext-batch reset --yes
imagenext-batch run
```

`reset` は、`cache_dir` の下の次世代版（`*.<画像の拡張子>.webp` / `.avif`）とその印（`.none`）、`state_dir` の下の記録を削除します。
ほかのファイルには触れないので、キャッシュのディレクトリにサイトのファイルが同居していても、ほかに
失うものはありません。先に `imagenext-watch` と常駐プログラムを止めてください。削除の前にキャッシュを検査します。詳しくは
[システムに変更を加えるコマンド](../reference/system-changes)を参照してください。

変換し直している間はオリジナルを配信するので、表示が壊れることはありません。
