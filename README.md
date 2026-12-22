# ZagSIP

A native desktop SIP client built with Rust and GPUI. Calling runs through statically linked baresip 4.12.0 on a dedicated engine thread, with SIP diagnostics and optional MCP call control. The desktop has no browser or webview runtime.

Windows builds and local engine tests are supported by this checkout. macOS/Linux builds, provider-specific trunks, and hardware audio still need platform validation. Development binaries are unsigned.

## Run

Install Rust 1.92+ and your platform's native build tools (Visual Studio C++ build tools on Windows). Node.js 20.18+ is needed for the optional MCP adapter and its tests, not for the desktop executable.

Prepare pinned sources and static OpenSSL development libraries first (see [embedded engine build](engine/README.md)). On Windows:

```powershell
./scripts/prepare-embedded-engine.ps1
```

```sh
cargo run --manifest-path native/Cargo.toml -j 1
# Or, with Node.js installed:
npm ci
npm run desktop
```

`npm run desktop:build` builds a release executable at `native/target/release/zagsip.exe` on Windows. See [release packaging](docs/releases.md) for downloadable installers and portable packages.

## Connect your line

Open **Settings → SIP accounts** (or **Set up account** in the workspace), enter your SIP credentials and select **Save & connect**. The form supports display name, server, domain, authentication username, outbound proxy, UDP/TCP/TLS, and custom SIP headers. A blank password keeps the existing saved password; passwords may be up to 256 bytes and contain any characters except line breaks and other control characters.

Drag to select text in an input field or the inspector's raw SIP message, then press **Ctrl+C** to copy. Double-click or press **Ctrl+A** to select all. Use **Shift+Left/Right** to adjust the selection. On macOS, use **Cmd** instead of **Ctrl**. The password field stays masked and cannot be copied.

The **Server** (`host[:port]`, IPv6 as `[2001:db8::1]:5060`) is where REGISTER and INVITE are sent. The **Domain** is the domain in your identity `sip:username@domain`; leave it blank when it equals the server. The **Outbound proxy** is a `sip:` URI with optional port and parameters, such as `sip:proxy.example.com:5061;transport=tcp`; when set, every request goes through it, so a domain different from the server cannot be combined with a proxy. The proxy's own `;transport=` parameter selects the transport to the proxy; without it the engine uses UDP or DNS selection rather than the account transport. `sips:` proxies are not supported by the engine; use `;transport=tls`. Profiles from the previous desktop keep using `%LOCALAPPDATA%/com.zagsip.desktop` on Windows.

**Register account** defaults to on for new and existing accounts. The requested registration expiry defaults to 300 seconds and accepts whole seconds from 1 to 86400. Very short intervals cause frequent re-REGISTER requests. The registrar can negotiate another interval or require a minimum. The status bar shows the effective expiry when the engine reports it, and MCP exposes it as `registrationState.effectiveExpirySeconds`. Turn registration off for direct calls or an IP-authenticated trunk. The connected account then shows **Registration disabled**, uses its configured identity and routing for calls, and can be saved without a password. Connect, Retry and account switching respect this setting.

While registered, ZagSIP rings for calls to any number or extension delivered to its SIP listener. Several numbers can share one registration. The display name only controls how your name appears in the From header. Anyone who can reach the listener may also send unsolicited calls. With registration disabled, incoming calls still need to match the SIP username.

On launch, ZagSIP restores the saved account and makes one connection attempt with it. Turn this off with **Settings → Connection → Connect automatically on launch**; the saved account then stays visible and waits for **Connect**. The status bar shows Connecting, Registering, Registered, Registration failed, or Disconnected. A failed connection or registration shows its reason with **Retry**, **Edit account**, and **Open logs** (the diagnostic folder); ZagSIP does not retry on its own. An empty inspector points to those recovery actions during a failure. **Disconnect** keeps the app offline for the rest of the session. A saved account that cannot be read back (damaged profile or unavailable saved credential) is reported instead of appearing unconfigured.

Saving, applying, and registering an account have separate outcomes. Account changes show when they are saved, pending, or applied. The applied message clears after a few seconds, while an apply failure remains visible even if a later registration event succeeds. MCP `get_status` exposes typed `registrationState` and `accountApply` objects alongside the existing `registration`, `registrationReason`, and `accountPending` fields. Account errors now live in `accountApply`, replacing the old `Account update failed` registration label. See [status compatibility](docs/architecture.md#registration-and-status-compatibility) for wire details.

The **Workspace** shows the dial pad and call controls beside the SIP inspector. During a call, a card above the number field shows the peer, a large timer, the call state, and **Hang up**. Muting shows a crossed-out microphone and a red **Microphone muted** warning. History, Settings, and AI access are separate tabs; while a call is active on one of those tabs, a call bar with a red **Hang up** stays at the bottom and also flags a muted microphone. Incoming calls request taskbar/dock attention and offer **Answer** and **Decline** in both the Workspace and the call bar. Attention display follows the operating system's behavior; the app does not take focus.

Settings can hold several accounts, for example one per provider, customer or lab. **New account** adds one, **Duplicate** copies an account's settings and asks whether to copy its saved passwords, and **Delete** removes an account and its saved passwords after confirmation. The **Account name** is a local label shown only in ZagSIP; names must be unique, and a blank name defaults to `username@domain`. Each account keeps a stable ID across renames and restarts. One account is selected at a time and is marked **Selected**; it is the account the engine uses once connected. Creating, editing or duplicating another account stores it without connecting. Deleting the selected account is refused during a call or pending dial; when idle it disconnects the engine and leaves no account selected, so the next launch stays offline until an account is selected again. Call history and SIP logs are unchanged by renames and deletions.

Switch accounts with the selector in the status bar, or with **Switch to this account** in Settings. While connected and idle, ZagSIP retires the current account and applies the chosen one without restarting the app or the engine. While offline, switching only selects the account for the next connection; **Switch & connect** in Settings also connects. During a call or a pending dial, a switch is refused and ZagSIP offers **Switch after calls**: the status bar shows the queued account with **Cancel switch**, the switch runs once every call has ended, and a newer choice replaces the queued one. New outbound dials are refused while a switch is queued; incoming calls can still ring and be answered on the current account, and the switch waits until they end too. ZagSIP never hangs up a call to switch. **Disconnect** cancels a queued switch. If a switch fails, the status bar says so, no account is applied, and dialing is refused until **Retry** or another switch succeeds. The selected account is remembered across restarts. Each call and SIP log entry records the account it belongs to, by ID and the name it had at the time, and the account name is shown in History.

Save account edits while connected: they apply immediately when idle, or after all calls end. A pending outbound dial also delays application. The embedded engine thread stays running. Custom headers are installed before the first REGISTER and apply to REGISTER and outgoing INVITE. Saves during a call keep the latest profile.

Display names allow spaces and up to 64 characters; quotes, backslashes, angle brackets, and control characters are rejected. Other account fields cannot contain spaces or semicolons due to the engine's account format. Header names must be SIP tokens and values cannot contain control characters. The engine owns Via, From, To, Call-ID, CSeq, Contact, Content-Length, Content-Type, Max-Forwards, Route, Record-Route, Authorization, Proxy-Authorization, Expires, and User-Agent (including compact aliases); duplicate overrides are blocked. Use the display-name field to set the name in From.

On Windows each account's password is stored in Windows Credential Manager, keyed to the application profile directory and the account ID, so one account's password never replaces another's. `accounts.json` never contains passwords. Other platforms currently retain the secret in memory for the process lifetime: after restart, Settings reports no saved password and Connect explicitly requests re-entry. A blank password preserves that account's saved secret. A missing or unreadable password is reported for the account it belongs to.

On first launch, the single `account-profile.json` profile and its saved password move into `accounts.json` as the selected account, with the same settings and startup behavior. The original file and credential are removed only after the new ones are saved; if moving fails, they stay in place and the move is retried on the next launch. Custom baresip configurations are preserved. Old plaintext accounts files are never read, rewritten or deleted by the embedded adapter. Re-enter and save the password once to use the protected store. Legacy executable/config-directory/control-port preferences are ignored. Custom engine configs are no longer selected through Settings; retain those files independently.

This version registers one account at a time; other saved accounts cannot receive calls. It starts one outbound conversation at a time. Incoming calls can still arrive during a conversation; the dialer prioritizes the incoming ringing call. Multiple-line management, transfers, contacts, tray behavior, device selection in the UI, recording, and AI voice streaming are future work. Audio currently uses the platform default device. Call history and redacted SIP messages are saved together in the application profile and restored on restart.

### SIP signaling NAT

**SIP signaling NAT** in the account editor is **Off** by default. **SIP outbound (RFC 5626)** asks the registrar for an outbound flow: REGISTER carries `Supported: gruu, outbound, path`, a `reg-id` and a `+sip.instance` (a random UUID drawn once per account and saved with it), and goes through the outbound proxy, or through the server when no proxy is set. It requires **Register account**. The setting is saved per account and applies when the account is applied, including on a live edit or switch.

The engine sends SIP keep-alives only when the registrar's 200 OK includes `Require: outbound`. A server that does not support RFC 5626 gets none, whatever the account says. The keep-alive starts with the first such 200 OK and keeps its interval through every refresh, even when a refresh changes `Flow-Timer` or leaves out `Require: outbound`. It ends when the flow fails. Disconnecting, switching accounts or registering again first unregisters, then closes the old flow (the SIP sockets and TCP/TLS connections are rebuilt), so no keep-alive outlives its registration; the next registration waits for that, at most 4 s. During a call the old connections stay open, as closing them would drop the call.

| Transport | Keep-alive | Interval |
| --- | --- | --- |
| UDP | STUN Binding on the SIP socket | The registrar's `Flow-Timer`, otherwise 29 s |
| TCP, TLS | CRLFCRLF ping, a missing pong for 10 s closes the connection | The registrar's `Flow-Timer`, otherwise 120 s, never below 20 s |

Each keep-alive goes out after 80–100% of the interval. When connected, the editor shows the keep-alive the engine runs for the active account, and MCP `get_status` reports it as `registrationState.sipOutbound` (`negotiated`, `transport`, `keepAlive`, `intervalSeconds`, `flowTimer`). If a keep-alive fails or the STUN-reported public address changes, registration fails with `SIP outbound flow failed (...)` and the engine registers again by itself after its RFC 5626 back-off (30–60 s after a first failure, longer after repeated ones); **Connect** retries at once.

ZagSIP offers no manual keep-alive interval and no keep-alive without SIP outbound. This needs adapter work, not engine changes: the pinned libre exports `sip_keepalive_start`, which takes a caller-chosen interval and works without outbound negotiation, but baresip's registration path only starts it from a `Require: outbound` response. The pinned engine also offers no manual public Contact/Via address and no rewrite of the Contact from `received`/`rport`, so ZagSIP exposes neither. Without SIP outbound, Contact and Via carry this device's local address; Via always includes `rport`, so a server can still answer through the NAT. Network interface changes are not followed; reconnect after changing networks.

### Audio encryption

Choose **Audio encryption** in the account editor. New and existing accounts start with **Off**.

| Policy | What ZagSIP offers | If the other side does not accept SRTP |
| --- | --- | --- |
| **Off** | Plain RTP | Audio is not encrypted |
| **Optional SRTP** | Plain RTP profile with an SRTP key | The call continues with **unencrypted audio** |
| **Required SRTP** | SRTP only | The call is rejected or ended, and no audio is sent |

The policy is what you ask for, not proof of encryption. Each call shows the result separately: the signaling transport (for example `Signaling: TLS`) and the negotiated audio (`Audio: SRTP (AES_CM_128_HMAC_SHA1_80)` or `Audio: not encrypted`).

The SRTP key travels inside the SIP messages (SDES). Use it with **TLS** transport, or anyone who can read the signaling can decrypt the audio. ZagSIP always verifies the TLS server certificate. TLS and SDES protect each hop: your SIP server sees the key, and the other party's leg may not be encrypted. DTLS-SRTP is not supported.

### Media traversal

Choose **Media traversal** in the account editor to control how the other party reaches your RTP audio. The outbound proxy routes SIP requests. SIP signaling NAT maintains the signaling path. Neither setting discovers or relays media addresses.

| Mode | Server and credentials | What the other party receives |
| --- | --- | --- |
| **Off** | None. The default for new and existing accounts. | Local media address and port |
| **STUN** | STUN server over UDP. The pinned module uses unauthenticated binding. | The address and port reported by the server |
| **TURN** | TURN server, username and password. Choose UDP or TCP for the connection to the server. | A relay address for UDP media |
| **ICE** | Choose STUN or TURN over UDP. Leave the STUN server blank for local candidates only. TURN needs a username and password. | Candidate addresses for connectivity checks with a compatible peer |

Enter a hostname or IP address with an optional port, for example `turn.example.com:3478`. Use brackets around IPv6 addresses. Enter credentials separately. ZagSIP configures no public service by default. It builds `stun:` and `turn:` URIs internally. This editor does not support `stuns:`, `turns:` or arbitrary URI parameters.

ICE gathers eligible local addresses, skipping loopback and link-local interfaces. STUN can add a server-reflexive address (your address as seen by the server). TURN can add both a relay and a server-reflexive address. If the server rejects an ICE allocation, the pinned engine tries a binding request there. ICE can therefore connect without using a relay. Choose **TURN** for a required relay. Gathering happens during call setup and can delay or prevent an INVITE even after successful SIP registration. If a STUN or TURN server over UDP never replies, the pinned engine retransmits with the default STUN timers, so the call fails after about 40 seconds without sending an INVITE. ICE uses shorter timers; in a loopback test with a silent TURN server the call failed after about 2 seconds.

The SIP and TURN passwords have separate keys in the same account credential store. Blank fields keep that account's saved passwords. Turning traversal off leaves the saved TURN password available for later use. **Duplicate** asks whether to copy both passwords and **Delete** removes both. A connected edit or queued switch waits for calls and pending dials to end. Only the applied account's traversal settings reach the engine.

Loopback tests cover synthetic media and signaling, including SIP outbound negotiation, UDP STUN and TCP CRLF keep-alives, flow loss and account isolation. Real NAT mappings, firewall behavior, TLS keep-alives, ICE peer negotiation and provider interoperability still need validation on the target network.

## Diagnostics

**Settings → Diagnostics** shows capture disk use and controls retention. By default ZagSIP keeps the latest 1,000 ended calls for up to 30 days. Set 1–3,650 days and 1–10,000 calls. Saving applies both limits immediately and removes older history and captures. Cleanup also runs on launch and after calls end. Live calls are exempt. The separate RTP limit (1–100,000 MB, default 1,000 MB) removes the oldest ended calls' audio files first. This version does not record audio.

The profile's `captures.db` stores a call's SIP traffic by Call-ID, including re-INVITEs and in-dialog requests. On upgrade, ZagSIP imports `call-history.json` once and removes the file after the import commits. Old history has no retroactive SIP packets. A storage error appears in a banner and calling remains available. ZagSIP retries unsaved history every second. If RTP cleanup fails, the warning stays visible until cleanup succeeds on launch, after a call ends or when you save retention settings. If another instance owns the database, close it and restart ZagSIP to resume saving. Calls made while storage is unavailable may only appear in memory.

The inspector defaults to inbound and outbound **SIP traffic**. Select **Events** for app diagnostics, **Unknown** for traffic without a known direction, or **All messages** to include everything. Inbound labels are blue, outbound labels are green, and event rows are compact and muted. SIP response summaries use neutral text for 1xx, green for 2xx, amber for 3xx, and red for 4xx–6xx. Reset filters returns to SIP traffic; JSON exports follow the selected filters.

Choose **Export JSON** in SIP Traffic or Call History, then pick a file in the save dialog. ZagSIP shows the saved path on success or an error if the export fails. Cancelling leaves files unchanged.

Choose **Export PCAP** on the current call or a History row to save the stored messages for that exact Call-ID as a Wireshark `.pcapng` file. In **SIP Traffic**, the same button exports the rolling session log with the current Call-ID, text and direction filters. Clear the filters to include standalone REGISTER and OPTIONS traffic. App events are excluded. If there are no matching packets, ZagSIP reports that and leaves the destination unchanged.

Each packet carries the stored redacted SIP text, including readable SIP from TLS connections. Review phone numbers, addresses and message bodies before sharing. ZagSIP reconstructs Ethernet, IPv4 or IPv6 and UDP headers. Packet comments identify the original transport, including TCP, TLS, WS and WSS. Missing or incompatible sockets use `192.0.2.1:5060` locally and `192.0.2.2:5060` remotely, reversed for inbound packets and marked as placeholders. Packets keep capture order and microsecond timestamps, falling back to the log time for older entries. For a message too large for one UDP datagram, use JSON. PCAP exports contain no audio.

The workspace inspector supports inbound/outbound filtering, full-text search, a Call-ID filter, raw messages, copying, and JSON exports. An empty inspector says whether to connect, wait for traffic, or reset filters that match nothing. The native module receives SIP packets and their inbound/outbound direction directly from libre's trace callback, plus native engine diagnostics. It does not parse stdout. Native packet logs in JSON exports, JSONL archives, and MCP responses include the observed `source` and `destination` sockets (IP and port) and `capturedAtUs` (Unix epoch microseconds). For outbound packets, `source` is the local socket, and for inbound packets, `destination` is the local socket. IPv6 link-local addresses omit the scope ID. The RFC 3339 `time` field displays that instant to milliseconds. Older entries omit unavailable metadata. SIP headers and text bodies are captured; this is not an RTP capture or a byte-exact PCAP.

ZagSIP redacts each SIP log once before it enters the engine queue, application state, disk, MCP responses or exports. To help debug 401/407 loops, `WWW-Authenticate` and `Proxy-Authenticate` challenges keep their public parameters. Digest `Authorization` and `Proxy-Authorization` keep username, realm, nonce, URI, algorithm, qop, nc and opaque. `Authentication-Info` keeps nextnonce, qop and nc. ZagSIP hides Digest `response`, `cnonce`, `rspauth`, `auts` and other credential parameters, plus the whole credential for schemes such as Bearer and Basic. It reads folded authentication headers as one value and hides the entire value if the parameter list is malformed or repeats a parameter.

The same redaction covers SRTP keys in SDP. A well-formed `a=crypto` line keeps its tag, cipher suite, lifetime and MKI; otherwise the whole value is hidden, as are `k=` and `a=key-mgmt` values. It also covers SIP and traversal URI passwords, ICE session passwords, and password assignments including STUN, TURN and JSON keys. A password in an otherwise public authentication parameter hides that whole parameter value, even when quoted escapes disguise it. Adjacent assignments keep separate boundaries. A quoted password can span lines, including text that looks like another header. ZagSIP checks the original boundaries before replacing any text, so a header inside a password cannot supply a Call-ID or method. When credential boundaries cross and the end of a value is ambiguous, ZagSIP hides the whole message.

ZagSIP removes terminal colors (SGR, `ESC [` followed by digits and semicolons and then `m`) in one pass. If an escape or C1 control remains anywhere, even at the edge of a SIP start line, the whole message becomes `[REDACTED]`. A hidden message keeps its direction, transport, sockets and capture time. Its raw text and summary are hidden, and ZagSIP keeps no Call-ID or method from it. Phone numbers, IP addresses, SDP, and bodies remain in diagnostics.

Recent logs are bounded to 1,000 entries; local JSONL files rotate at 5 MiB with two archives. Oversized messages/lines are capped at 128 KiB. **Clear captured logs** clears the inspector's memory. Disk archives and saved call captures remain. Standalone REGISTER and OPTIONS traffic uses only the rolling log. While an INVITE awaits a call event, ZagSIP keeps the first 32 messages for that Call-ID. These reservations expire after 10 minutes and only the newest 256 are kept. Under a SIP flood, queued messages are bounded by memory and excess ones are dropped with a warning; messages of live calls are kept first. The log directory appears in Settings. Disk logging errors appear in the inspector.

## MCP

Open **AI access**, enable **Allow AI access**, and copy the discovery path into your assistant configuration:

```json
{
  "mcpServers": {
    "zagsip": {
      "command": "node",
      "args": [
        "--import",
        "/absolute/path/to/ZagSIP/node_modules/tsx/dist/loader.mjs",
        "/absolute/path/to/ZagSIP/mcp/index.ts"
      ],
      "env": {
        "ZAGSIP_DISCOVERY": "/path/shown/in/the/desktop/mcp.json"
      }
    }
  }
}
```

The desktop generates configuration only when it can find both `mcp/index.ts` and the installed tsx loader. Otherwise AI access shows installation instructions and disables Copy configuration. The generated loader argument is a file URL so it also works with Windows drive paths and spaces. Use forward slashes or escaped backslashes for Windows paths. You can also run `npm run mcp` from this checkout with the same environment variable. The desktop must remain open. Every tool uses the **same native state and validation as the UI**, and AI access lists them:

`get_status`, `list_sip_accounts`, `switch_sip_account`, `make_call`, `answer_call`, `end_call`, `set_hold`, `set_mute`, `send_dtmf`, `get_sip_logs`, `get_call_history`.

Assistants address saved accounts by their stable ID, never by label. A typical flow:

1. `list_sip_accounts` returns each account's `id`, local `label`, SIP `identity`, `hasCredential`, `mediaTraversal`, `mediaEncryption`, `hasTraversalCredential`, and `selected`/`active`/`pending` flags. It omits passwords, traversal servers and usernames, and custom header values.
2. `switch_sip_account { "accountId": "…", "mode": "ifIdle" }` switches like the desktop selector. `ifIdle` (the default) refuses during a call or pending dial; `afterCallsEnd` queues the switch until every call ends, and the queued account shows as `pendingAccountId` until it is applied, replaced, or canceled. While offline the account is only selected unless `"connect": true` is passed. Switching to the active account cancels a queued switch. Repeating a request for the same account is safe.
3. `get_status` reports `selectedAccountId`, `activeAccountId` and `pendingAccountId`, a typed `accountSwitch` (`idle`, `queued`, `switching`, or `failed` with the target `accountId` and `error`), and `accountApply` (did the account apply?) and `registrationState` (did the registrar accept it?) as separate outcomes. A switch result is only an acknowledgment, so check status before dialing.
4. `make_call { "target": "204", "accountId": "…" }` dials only if that account is active; otherwise it fails without switching or dialing on another line.

Account creation, editing, deletion and password changes remain desktop-only.

The bridge listens on a random loopback port, requires a random bearer token stored in the discovery file, rejects browser-origin requests, and restricts remote operations. The MCP adapter refuses non-loopback discovery and redirects. AI access starts disabled on every launch; disabling it immediately denies queued tool calls as well as subsequent calls. Enabling it authorizes connected assistants to act without another prompt. Requests are audited in diagnostics. A timeout is ambiguous: an action may have occurred, so check state before retrying. AI control uses the local microphone/speakers; it does not give an AI model a voice or audio stream.

## Verify

```sh
npm run build          # MCP TypeScript check
npm test
npm run test:native
npm run check:native
npm run test:desktop   # launch native UI, capture all four tabs, exit
```

Desktop smoke snapshots and the report are written to ignored `artifacts/native-smoke/`; smoke mode uses an isolated profile. Exercise calls and account failures without native dependencies with:

```sh
cargo run --manifest-path native/Cargo.toml --no-default-features --features desktop,test-fixture -- --self-test artifacts/native-smoke --fixture-intents
```

Fixture runtime tests inject an in-process implementation of the baresip intent interface. They do not launch an engine executable or open a control listener. Real SIP/media tests are opt-in and use numeric loopback addresses, one embedded DUT and a separate test-only pinned baresip peer. See [engine validation](engine/README.md) for commands and limits.

The desktop no longer has engine process crash isolation: a native media-stack fault terminates ZagSIP. Disconnect removes the account and calls while retaining the initialized SIP stack; quitting joins the engine thread after full cleanup. A SIP transport listener can remain until application shutdown; no ctrl_tcp listener is created.
