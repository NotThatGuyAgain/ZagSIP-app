#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
sources="${ZAGSIP_ENGINE_SOURCES:-$root/engine/local/baresip/sources}"
assets="$root/engine/local/embedded-assets"
: "${OPENSSL_ROOT_DIR:?Set OPENSSL_ROOT_DIR to a static OpenSSL installation (brew --prefix openssl@3 on macOS)}"
mkdir -p "$sources" "$assets/audio"
for entry in re:65555dad439de9d6a81b3ee6092b9c096585249b baresip:9cfab81550acc4bd38d6580d79b45cc6eea65cd6; do
    name="${entry%%:*}"
    sha="${entry#*:}"
    if [[ ! -f "$sources/$name/CMakeLists.txt" ]]; then
        git clone --depth 1 --branch v4.12.0 "https://github.com/baresip/$name.git" "$sources/$name"
    fi
    [[ "$(git -C "$sources/$name" rev-parse HEAD)" == "$sha" ]] || { echo "Wrong $name source commit; existing sources preserved." >&2; exit 1; }
done
[[ -f "$OPENSSL_ROOT_DIR/lib/libssl.a" && -f "$OPENSSL_ROOT_DIR/lib/libcrypto.a" ]] || { echo 'Static OpenSSL archives are required.' >&2; exit 1; }
cp "$sources/baresip/share/"*.wav "$assets/audio/"
cp "$sources/baresip/LICENSE" "$assets/BARESIP-LICENSE.txt"
cp "$sources/re/LICENSE" "$assets/LIBRE-LICENSE.txt"
cp "$OPENSSL_ROOT_DIR/LICENSE.txt" "$assets/OPENSSL-LICENSE.txt"
# Keep the CA bundle date and hash in sync with prepare-embedded-engine.ps1.
ca_date=2026-12-03
ca_sha=e356a5219f234da64b8589947e3a6f1ed9fc0906358c8d354d804bf3c0ff2f12
curl --fail --location --retry 3 "https://curl.se/ca/cacert-$ca_date.pem" -o "$assets/ca-bundle.download"
if ! echo "$ca_sha  $assets/ca-bundle.download" | shasum -a 256 --check; then
    rm -f "$assets/ca-bundle.download"
    echo 'CA bundle does not match its pinned SHA-256.' >&2
    exit 1
fi
mv "$assets/ca-bundle.download" "$assets/ca-bundle.crt"
echo "Sources: $sources"
echo "Assets: $assets"
