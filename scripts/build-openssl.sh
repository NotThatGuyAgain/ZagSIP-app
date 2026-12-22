#!/usr/bin/env bash
# Builds the pinned static OpenSSL for macOS release packages.
# To update: change both values, using the .sha256 file on the OpenSSL release page.
set -euo pipefail
version=3.5.10
sha=809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03
[[ "$(uname -s)" == Darwin ]] || { echo 'This script builds OpenSSL for macOS.' >&2; exit 1; }
prefix="${1:?Usage: build-openssl.sh /absolute/install/directory}"
[[ "$prefix" == /* ]] || { echo 'The install directory must be an absolute path.' >&2; exit 1; }
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
curl --fail --silent --show-error --location --retry 3 -o "$work/openssl.tar.gz" \
    "https://github.com/openssl/openssl/releases/download/openssl-$version/openssl-$version.tar.gz"
echo "$sha  $work/openssl.tar.gz" | shasum -a 256 --check
tar -xzf "$work/openssl.tar.gz" -C "$work"
cd "$work/openssl-$version"
# A root-owned openssldir: the app must not load OpenSSL settings from a user-writable path.
./Configure "darwin64-$(uname -m)-cc" no-shared no-tests no-docs \
    --prefix="$prefix" --libdir=lib --openssldir=/private/etc/ssl
make -j "$(sysctl -n hw.ncpu)" build_sw >"$work/build.log" 2>&1 || { tail -50 "$work/build.log" >&2; exit 1; }
make install_sw >"$work/install.log" 2>&1 || { tail -50 "$work/install.log" >&2; exit 1; }
cp LICENSE.txt "$prefix/LICENSE.txt"
echo "OpenSSL $version: $prefix"
