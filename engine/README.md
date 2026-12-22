# Embedded SIP engine

The default desktop statically links baresip and libre **4.12.0** and OpenSSL. It needs no engine executable, account/config file, menu module or control TCP port. Settings contains SIP account metadata and User-Agent. Windows passwords use Credential Manager; other platforms currently retain passwords only in memory. Re-enter the password once when migrating an older plaintext profile; old files are preserved independently.

## Windows build

Install Rust (MSVC target), Visual Studio 2022 C++ tools, CMake and OpenSSL x64 development files with **MD static** `libssl_static.lib` / `libcrypto_static.lib`. Import libraries with similar names do not produce a self-contained executable.

```powershell
./scripts/prepare-embedded-engine.ps1
cargo build --manifest-path native/Cargo.toml --release -j 2
./scripts/package-native.ps1 -Executable native/target/release/zagsip.exe
```

Source acquisition is explicit; ordinary Cargo builds are offline. Both source repositories are verified at immutable commits:

- libre: `65555dad439de9d6a81b3ee6092b9c096585249b`
- baresip: `9cfab81550acc4bd38d6580d79b45cc6eea65cd6`

The preparation scripts also download a dated CA bundle from curl.se and reject it unless its SHA-256 matches the pinned value.

Sources live in ignored `engine/local/baresip/sources`, or set `ZAGSIP_ENGINE_SOURCES` to a shared source directory containing `re` and `baresip`. Windows preparation respects `OPENSSL_ROOT_DIR` or detects `OpenSSL-Win64` and `OpenSSL` under Program Files, validates the development files, and exports the selected root to the current shell and subsequent GitHub Actions steps. Direct Cargo builds default to `C:/Program Files/OpenSSL-Win64` unless `OPENSSL_ROOT_DIR` is set; `OPENSSL_STATIC_LIB_DIR` defaults to its `lib/VC/x64/MD` directory. CMake builds only library targets with Release `/MD`, compatible with the Rust MSVC runtime. Cargo/CMake reuse their build outputs; `CARGO_TARGET_DIR` can point to an existing cache.

The linked module set is `auconv;auresamp;g711;netroam;stun;turn;ice;wasapi;aufile;ausine;echo;srtp` on Windows. The engine loads required modules explicitly and fails startup on a missing module. `account`, `menu`, `ctrl_tcp`, `debug_cmd` and `uuid` are excluded. No bindgen/libclang is needed: C owns upstream layouts, enums and variadic APIs behind a small fixed-arity shim.

The package contains `zagsip.exe`, three license notices, CA trust, ring sounds and app-local Microsoft C++ runtime DLLs from the Visual Studio redistributable directory. It contains no baresip executable or OpenSSL DLLs. The package script requires an empty destination and rejects unexpected engine executables/DLLs. See [release packaging](../docs/releases.md) for the Windows installer, portable ZIP and macOS disk images. The Windows CI workflow separately checks fixtures, native screens, embedded lifecycle, and the shipping build/package.

macOS/Linux build branches select coreaudio and pulse/alsa respectively. The release workflow builds macOS on native Apple Silicon and Intel runners with a pinned static OpenSSL built by `scripts/build-openssl.sh`, but those packages need platform and hardware validation before distribution. Linux packaging is not configured. Only Windows Credential Manager persistence is implemented; other platforms need password re-entry after process exit.

## Verification

Fast fixture and MCP verification requires no C toolchain:

```powershell
cargo test --manifest-path native/Cargo.toml --no-default-features --features test-fixture -j 2
npm ci
npm test
npm run build
npm run test:desktop
```

The desktop smoke uses an isolated profile and feature-gated in-process intent fixture. A normal desktop build cannot select it. Real lifecycle checks:

```powershell
cargo test --manifest-path native/Cargo.toml --no-default-features --features embedded-engine --test embedded -- --test-threads=1
```

Real SIP/RTP tests use synthetic accounts, numeric loopback addresses and generated tones, never saved accounts or a PBX:

```powershell
$env:ZAGSIP_TEST_PEER_EXE = (Resolve-Path engine/local/baresip/baresip.exe).Path
cargo test --manifest-path native/Cargo.toml --no-default-features --features embedded-engine --test real_engine -- --ignored --test-threads=1
```

Only the test peer uses a separate process and ctrl_tcp protocol. `scripts/build-engine.ps1` remains a test-peer builder; its executable and OpenSSL DLLs must never be included in the desktop package. The embedded DUT verifies digest registration, first REGISTER/INVITE headers/display name, live account replacement, inbound/outbound calls, hold SDP, DTMF reception and two-way WAV media including a mute interval. Those checks do not establish hardware audio, TLS trust, NAT or provider interoperability.

Disconnect removes the UA while retaining the SIP stack. It can leave SIP transport sockets open until shutdown. Libre's Windows queue briefly creates an internal socket-pair listener at initialization; there is no persistent unauthenticated engine-control listener. Full process shutdown joins native and event threads. A fault in the linked C stack terminates the desktop; no process-isolated fallback is shipped.
