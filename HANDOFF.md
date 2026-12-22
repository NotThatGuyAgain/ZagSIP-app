# Handoff: native Slint UI, hot account edits, custom SIP headers

Branch: `native-slint-ui` (from `main` @ `da5191f`). Changes remain uncommitted.

## Implementation status (2026-10-20)

The plan below is implemented. The desktop now uses Slint with a native window and software renderer. Account display names and custom headers are editable, connected saves replace the UA without restarting the engine, and saves during calls/pending dials apply when idle. Frontend/Tauri dependencies and browser tests are removed. CI, MCP-only npm tooling, and documentation use `native/`.

The UI was subsequently revised into a compact softphone with a persistent call bar, a red Hang up control on every page, icon buttons, and smaller typography. Hang up also bypasses unrelated UI busy state and can cancel an outbound dial before a call ID arrives.

Verification: native build, 23 backend tests, two MCP tests, TypeScript check, five-screen native smoke with actual UI callbacks, and both opt-in real baresip tests (SIP headers/live edits plus digest/RTP audio). Smoke artifacts are under ignored `artifacts/native-smoke/`.

Correction to the original plan: custom values must percent-encode all reserved URI-header delimiters and UTF-8 bytes, including `=`, quotes, spaces, and `%`. Encoding only spaces and `%` leaves valid SIP values undecoded in baresip. Empty values use encoded optional whitespace. The loopback real-engine tests explicitly bind their engine interface to loopback.

Run `npm run desktop` or open `native/target/debug/zagsip.exe`. Provider-specific accounts and physical audio devices still need validation. The original plan is retained below for context.

## Original handoff state
- `git mv src-tauri native` (staged). `.gitignore` now ignores `native/target/` and `native/gen/`.
- Nothing else changed. Every path below uses the new `native/` location.

## User decisions (2026-10-20)
1. **No webview.** The app is Tauri (WebView2), not Electron as the user thought, but their complaint still applies. Rewrite the UI in **Slint** (crate `slint` 1.18.x, `slint-build`). Keep the Rust core (`zagsip_core`) as it is.
2. **Remove all flavor and marketing text.** That covers eyebrows ("A LITTLE LESS NOISE…"), headlines ("Your calls, in focus.") and subtitles, the "Local by design" badge, the brand tagline "THE CLEARER CONNECTION", "PERSONAL WORKSPACE", "My workspace / LOCAL", the empty-state slogans, the "Native where it matters" card, and the footer "Built for clearer conversations". Use plain page titles only: Phone, Call history, SIP inspector, AI access, Settings. Brand is just "ZagSIP" plus the icon.
3. **Display name** and **arbitrary custom SIP headers**. The user's words: "modify the headers as I please".
4. **Editing the SIP account must not require disconnecting the engine.**

## Backend plan (`native/src`)
### account.rs
- Add `display_name: String` and `headers: Vec<Header { name, value }>` to `AccountProfile`, both with serde defaults.
- Account line: `"Display" <sip:user@registrar;transport=..>;auth_user=..;auth_pass=..;regint=0;audio_codecs=...[;outbound=..]`.
  - **regint=0 is deliberate.** Baresip must not REGISTER before the custom headers are attached.
- Display name validation: max 64 characters, no `"`, `\`, `<`, `>` or control characters. Spaces are allowed.
- Header name validation: RFC 3261 token characters. Value validation: no CR, LF or other control characters.
- Reject stack-owned headers, because baresip appends custom headers and duplicates break SIP: Via, From, To, Call-ID, CSeq, Contact, Content-Length, Content-Type, Max-Forwards, Route, Record-Route, Authorization, Proxy-Authorization, Expires, User-Agent.
  - User-Agent comes from `ua_init(software)` in baresip `main.c`. Overriding it needs a patch in `scripts/build-engine.ps1`, which is a possible follow-up.
- The config file does not depend on the account, so account edits never need an engine restart.

### runtime.rs
- Add a `provision(session)` sequence, run under the `operations` lock. It sends ctrl_tcp commands (verified in `engine/static-reference.tmp`):
  1. `uadelall`
  2. `uanew <account line>`. The OK response echoes the line including `auth_pass`, so never log OK data. Error paths already go through `redact()`.
  3. `uaaddheader <Name>=<percent-encoded value> 0` for each header. Encode `%` → `%25` and space → `%20`, because `menu_ua_carg` splits on spaces and `uri_header_unescape` decodes the value.
  4. `uareg 300 0` to register.
  - Custom headers are applied to REGISTER and outgoing INVITE (`ua.c` lines 223 and 959).
- `connect`: in managed mode (`config_dir == directory/account`), run `provision` after the control socket opens. In unmanaged mode, keep the current behavior.
- `saveAccount`: remove the "Disconnect before changing" guard.
  - Offline: save only.
  - Connected with no live call: save, then provision immediately.
  - Live call: save, set `Snapshot.account_pending = true` (new field), then provision from the event handler once every call has ended. `event()` is synchronous, so it needs `tokio::spawn` with the Arc upgraded from the Weak.
  - Return `{settings, applied: "now" | "afterCall" | "saved"}`.
- Test fixture (`native/tests/support/engine_fixture.rs`): append each received command to `<config dir>/commands.log`, so tests can assert the provision sequence. Fixture `reginfo` already returns OK.
- New tests:
  - Hot edit while connected sends `uadelall`, `uanew`, `uaaddheader`, `uareg` without restarting the engine.
  - An edit during a live call is deferred until the call closes.
  - Header and display-name validation.
  - Update `tests/account.rs`, which asserts `regint=300` in the file. That becomes `regint=0`.

## Slint UI plan
- `native/Cargo.toml`:
  - Drop `tauri` and `tauri-build`, and drop the `desktop` and `custom-protocol` features. Remove `tauri.conf.json`.
  - Add `slint`, `rfd` (native save/open dialogs), `arboard` (clipboard), and build-deps `slint-build` and `winresource` (Windows only, exe icon from `icons/icon.ico`).
  - Keep `[lib] zagsip_core`, the `test-fixture` feature and the `zagsip-engine-fixture` bin. The `zagsip` bin should require a `desktop` feature that pulls in slint, so `cargo test --no-default-features` stays light.
- `build.rs`: `slint_build::compile_with_config("ui/app.slint", CompilerConfiguration::new().with_style("fluent".into()))`, plus winresource on Windows.
- `main.rs`:
  - Keep `windows_subsystem = "windows"`.
  - Build a tokio multi-thread runtime and `block_on(Runtime::new(app_local_data_dir, emit))`. The data dir was Tauri's `app_local_data_dir` (`%LOCALAPPDATA%\com.zagsip.desktop`). Keep that path so saved accounts survive, using the `dirs` crate or `LOCALAPPDATA`.
  - `emit` → `slint::invoke_from_event_loop` updates models through a `Weak<AppWindow>`.
  - UI callbacks → `handle.spawn(dispatch(..., remote=false))`, then post the result or error back to the event loop.
  - On window close: `block_on(runtime.shutdown())`.
- Models:
  - Calls: a `VecModel`.
  - Logs: a lightweight row model (id, time, direction, level, summary, transport, call_id), filtered in Rust by query and direction. `raw` is held separately and pushed to a `selected-raw` property when a row is selected.
  - Updates arrive at up to 10 Hz with up to 1000 logs.
  - A 1 s `slint::Timer` updates the live call timer.
- Screens:
  - Sidebar nav.
  - Phone page: line status, dialer/keypad, current call with mute/hold/answer/hangup/DTMF, recent calls, recent SIP activity.
  - Call history, with export through an rfd save dialog.
  - SIP inspector: search, direction filter, list plus a read-only monospace `TextEdit` for the raw message, Call-ID filter, copy, export, clear.
  - AI access: switch, MCP config snippet, copy discovery path, the nine-tool list.
  - Settings:
    - Account form: display name, registrar, user, auth user, password, transport ComboBox, outbound proxy, and an editable header list with add/remove rows. The button reads "Save & connect" when offline and "Save" when connected. Show the apply status.
    - Engine form: executable and config dir with Browse buttons, port, Connect/Disconnect.
    - Log directory.
- Use the system font. Keep the green accent `#1b795e`, text `#25352f`, background `#f7f9f8`, lines `#e7ece9`. Check in the Slint crate source whether `Palette.color-scheme` can be forced to light.
- Icons: convert the lucide icon nodes from `node_modules/lucide-react/dist/esm/icons/*.js` into `native/ui/icons/*.svg` (ISC license) and use them with `colorize`.

## Cleanup
- Delete the React/Vite/Tauri frontend: `src/`, `index.html`, `vite.config.ts`, `playwright.config.ts`, `tests/browser/`, `scripts/desktop-smoke.mjs`, `dist/`.
- Trim `package.json` to the MCP needs: `@modelcontextprotocol/sdk`, `zod`, `tsx`, `typescript`, `@types/node`, `prettier`.
- New scripts: `desktop` = `cargo run --manifest-path native/Cargo.toml`; update `test:native` and `check:native` to the `native/` paths.
- Optional replacement for the CDP smoke check: a `zagsip.exe --self-test` mode that initializes the runtime, checks engine detection and exits.
- Update `.github/workflows/windows-usable.yml`: paths `native/**`, a cargo build in place of `tauri build`, and the artifact `native/target/debug/zagsip.exe`.
- Update `README.md` and `docs/architecture.md`. Drop the webview wording and document hot account edits, custom headers and their limits.

## Verify
`npm test`, `cargo test --manifest-path native/Cargo.toml --no-default-features --features test-fixture -j 2`, `cargo build --manifest-path native/Cargo.toml -j 1`, launch the exe, and the opt-in real-engine test (`ZAGSIP_ENGINE_EXE=engine/local/baresip/baresip.exe`). The real-engine test should check that the display name appears in From and a custom header appears in REGISTER and INVITE.
