# Tools to generate pkg.imagenext.net: apt-ftparchive, createrepo_c, rpmsign, gpg.
# Pinned to a Debian release so a rerun gives the same indexes (signatures carry a timestamp).
FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      apt-utils dpkg-dev createrepo-c rpm gnupg xz-utils zstd ca-certificates coreutils findutils \
 && rm -rf /var/lib/apt/lists/*
COPY generate.sh /usr/local/bin/pkgsite-generate
COPY static /usr/local/share/pkgsite/static
ENTRYPOINT ["/usr/local/bin/pkgsite-generate"]
