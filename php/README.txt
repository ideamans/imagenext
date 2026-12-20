image/next for PHP (imagenext-php)
==================================

WebP / AVIF for sites on shared hosting (Apache with .htaccess, and PHP).
Manual: https://imagenext.net/en/php/get-started

1. Upload the imagenext/ folder into the document root (public_html, www, ...), as it is.
   Include imagenext/.htaccess (some FTP clients hide files starting with a dot) and upload
   the bin/ folder in binary mode.
2. Open https://<your site>/imagenext/imagenext.php?setup in a browser. It suggests an admin
   token and the line to put in imagenext/config.php.
3. Log in with the token. The page checks the host and shows the .htaccess block to paste at
   the top of the site's .htaccess.
4. Click "Convert now" to convert the existing images. New images are converted on their first
   request.

After changing conversion settings in config.php (policy, quality), imagenext.php rebuilds the cache by
itself in the background; ?status shows the progress.

To update, replace imagenext.php, .htaccess and bin/ and keep your config.php.
To remove, delete the image/next block from the site's .htaccess first, then the imagenext/ folder.

---

image/next for PHP（imagenext-php）
レンタルサーバー（Apache の .htaccess と PHP）のサイトを WebP / AVIF にします。
マニュアル: https://imagenext.net/ja/php/get-started

1. imagenext/ フォルダをそのままドキュメントルート（public_html・www など）にアップロードします。
   imagenext/.htaccess も含めてください（FTP ソフトによってはドットで始まるファイルを隠します）。
   bin/ フォルダはバイナリモードでアップロードします。
2. ブラウザで https://<サイト>/imagenext/imagenext.php?setup を開きます。管理用トークンと、
   imagenext/config.php に書く行を提案します。
3. トークンでログインします。サーバーの確認結果と、サイトの .htaccess の先頭に貼るブロックが表示されます。
4. 「今すぐ変換」で既存の画像を変換します。新しい画像は最初のリクエストで変換されます。

config.php の変換の設定（policy・画質）を変えると、imagenext.php が裏で自分でキャッシュを作り直します。
進み具合は ?status に出ます。

更新は imagenext.php・.htaccess・bin/ を置き換えます（config.php は残します）。
削除は、サイトの .htaccess から image/next のブロックを消してから imagenext/ フォルダを消します。
