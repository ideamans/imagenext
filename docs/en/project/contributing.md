---
title: Contributing
description: How to build, test and contribute to image/next.
---

# Contributing

English is the project language for code, comments, issues and pull requests.

## Build and test

```sh
git clone --recursive https://github.com/ideamans/imagenext
cd imagenext
cargo test --release
```

The bundled encoders are built from git submodules with CMake (Ninja if available; `nasm` on x86).

## What every change must keep

- **No C code parses untrusted bytes.** Decoders are Rust; encoders receive pixels.
- **The output looks like the original in a browser.** Changes to decoding or color update the
  [input variations](../conversion/variations) matrix and its tests.
- **Equivalence with the reference encoders.** Encoder settings follow cwebp / gif2webp / avifenc; the
  equivalence tests compare against modernimage-lite.
- **The cache layout is a contract between forms.**

## Documentation

This site is written in English first; the Japanese pages follow. The site is in `docs/`:

```sh
cd docs && bun install && bun run dev
```
