#!/bin/sh
# Unit tests of imagenext.php (no web server, no Composer) in docker, on the oldest and a current PHP:
#
#   php/tests/unit.sh [filter]                 # php:7.4-cli and php:8.3-cli
#   IMAGES="php:8.4-cli" php/tests/unit.sh     # other images
#   php php/tests/unit.php [filter]            # with a local PHP
set -u
here=$(cd "$(dirname "$0")/.." && pwd)
rc=0
for image in ${IMAGES:-php:7.4-cli php:8.3-cli}; do
    echo "### $image"
    docker run --rm -v "$here:/php:ro" "$image" php /php/tests/unit.php "$@" || rc=1
done
exit $rc
