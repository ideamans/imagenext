# Apache (www-data) + PHP-FPM running as the site's own user, as on rental servers:
# the document root belongs to `user1`, PHP runs as user1, Apache reads as www-data.
FROM php:8.3-fpm
RUN apt-get update && apt-get install -y --no-install-recommends apache2 unzip && rm -rf /var/lib/apt/lists/* \
 && a2enmod rewrite headers proxy_fcgi >/dev/null \
 && useradd -m -s /bin/sh user1 && mkdir -p /home/user1/public_html && chown -R user1:user1 /home/user1 && chmod 0711 /home/user1 \
 && sed -i 's/^user = .*/user = user1/; s/^group = .*/group = user1/' /usr/local/etc/php-fpm.d/www.conf \
 && printf '%s\n' \
   '<VirtualHost *:80>' \
   '  DocumentRoot /home/user1/public_html' \
   '  <Directory /home/user1/public_html>' \
   '    AllowOverride All' \
   '    Require all granted' \
   '  </Directory>' \
   '  <FilesMatch "\.php$">' \
   '    SetHandler "proxy:fcgi://127.0.0.1:9000"' \
   '  </FilesMatch>' \
   '  DirectoryIndex index.php index.html' \
   '</VirtualHost>' > /etc/apache2/sites-available/000-default.conf
CMD ["sh", "-c", "php-fpm -D && exec apachectl -D FOREGROUND"]
