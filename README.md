<p align="center">
  <img src="native/icons/icon.svg" alt="ZagSIP logo" width="112">
</p>

<h1 align="center">ZagSIP</h1>

<p align="center">A native desktop SIP client for making test calls and inspecting SIP traffic.</p>

- **Call and inspect side by side.** The dial pad and call controls sit next to a live SIP inspector.
- **Several accounts.** Save one per provider, customer or lab, and switch between them. One registers at a time.
- **Calls you can export.** History keeps each call's SIP messages, which you can save as JSON or Wireshark `.pcapng`.
- **Credentials redacted.** Passwords and digest secrets are removed before SIP logs are shown, saved or exported.
- **SRTP when you need it.** Off, optional or required per account, and each call shows what was negotiated.
- **Optional AI access.** Let an assistant place and control calls through MCP. Off by default.

Built with Rust and GPUI on a statically linked [baresip](https://github.com/baresip/baresip) engine. No browser or webview.

## Install

Installers for Windows and macOS 15+ appear on the [Releases](https://github.com/NotThatGuyAgain/ZagSIP-app/releases) page once published. They carry no publisher signature, so your system may warn before opening them.

Windows is the main platform. macOS and Linux builds, hardware audio and individual SIP providers still need validation.

## Build from source

You need Rust 1.92+, CMake, static OpenSSL libraries and your platform's C++ build tools. The [engine guide](engine/README.md) has the details.

On Windows:

```powershell
./scripts/prepare-embedded-engine.ps1
cargo run --manifest-path native/Cargo.toml -j 1
```

On macOS, set `OPENSSL_ROOT_DIR` and run `scripts/prepare-embedded-engine.sh` instead, as shown in [release packaging](docs/releases.md#build-locally-on-macos).

## First call

1. Open **Settings → SIP Accounts**.
2. Enter your server, username and password, then select **Save & connect**.
3. Wait for **Registered** in the status bar, then dial from the **Workspace**.

If registration fails, the status bar shows the reason with **Retry**, **Edit account** and **Open logs**.

## Documentation

| Guide | Covers |
| --- | --- |
| [Using ZagSIP](docs/usage.md) | Accounts, registration, switching, calls, SRTP, SIP keep-alive, STUN/TURN/ICE, passwords |
| [Diagnostics](docs/diagnostics.md) | SIP inspector, exports, retention, what is redacted |
| [AI access](docs/mcp.md) | MCP setup, tools and safeguards |
| [Embedded engine](engine/README.md) | Engine build, linked modules, engine tests |
| [Releases](docs/releases.md) | Installers, versioning, signing status |
| [Architecture](docs/architecture.md) | Module design and data flow |

## Development

These checks need no embedded engine. The npm commands need Node.js 20.18+.

```sh
npm ci
npm run build          # MCP TypeScript check
npm test               # MCP adapter tests
npm run test:native    # Rust tests with the fixture engine
npm run test:desktop   # launch the UI, capture all four tabs, exit
```

`test:desktop` uses an isolated profile and writes its snapshots to `artifacts/native-smoke/`. See [AGENTS.md](AGENTS.md) for contribution conventions.

## Security

Report vulnerabilities privately, as described in [SECURITY.md](SECURITY.md).

## License

[Apache License 2.0](LICENSE).
