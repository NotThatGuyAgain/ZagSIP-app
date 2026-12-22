# Using ZagSIP

- [Set up an account](#set-up-an-account)
- [Registration](#registration)
- [Connecting and recovering](#connecting-and-recovering)
- [Several accounts](#several-accounts)
- [Calls](#calls)
- [SIP signaling NAT](#sip-signaling-nat)
- [Audio encryption](#audio-encryption)
- [Media traversal](#media-traversal)
- [Passwords and saved files](#passwords-and-saved-files)
- [Text selection and copying](#text-selection-and-copying)
- [Current limits](#current-limits)

## Set up an account

Open **Settings → SIP Accounts**, or **Set up account** in the Workspace. Enter your SIP credentials and select **Save & connect**.

| Field | What it does |
| --- | --- |
| **Account name** | A local label shown only in ZagSIP. Must be unique. Blank means `username@domain`. |
| **Display name** | Your name in the From header. Up to 64 characters; spaces are allowed. Quotes, backslashes, angle brackets and control characters are rejected. |
| **Server** | Where REGISTER and INVITE are sent, as `host[:port]`. Write IPv6 as `[2001:db8::1]:5060`. |
| **Domain** | The domain in your identity `sip:username@domain`. Leave blank when it equals the server. |
| **Username** | The user part of your identity, without `sip:` or `@domain`. |
| **Auth username** | The username for digest authentication. Blank means the same as **Username**. |
| **Password** | Up to 256 bytes, any characters except line breaks and other control characters. Blank keeps the saved password. |
| **Transport** | UDP, TCP or TLS. |
| **Outbound proxy** | A `sip:` URI, for example `sip:proxy.example.com:5061;transport=tcp`. |
| **Custom SIP headers** | Added to REGISTER, including the first one, and to outgoing INVITE. |

The server, domain and usernames cannot contain spaces or semicolons, because of the engine's account format.

### Outbound proxy

When a proxy is set, every request goes through it. You therefore cannot combine a proxy with a domain that differs from the server.

The proxy's own `;transport=` parameter selects the transport to the proxy. Without it, the engine uses UDP or DNS selection, not the account transport. The engine does not support `sips:` proxies; use `;transport=tls`.

### Custom headers

Header names must be SIP tokens, and values cannot contain control characters. You cannot override the headers the engine owns, including their compact forms: Via, From, To, Call-ID, CSeq, Contact, Content-Length, Content-Type, Max-Forwards, Route, Record-Route, Authorization, Proxy-Authorization, Expires and User-Agent. To set the name in From, use the display name.

### Editing while connected

Saved edits apply immediately when idle, or after all calls and pending dials end. If you save more than once during a call, the latest version applies. The engine keeps running.

Saving, applying and registering are separate steps with separate results. ZagSIP shows whether changes are saved, pending or applied. The applied message clears after a few seconds. An apply failure stays visible, even if a later registration succeeds.

## Registration

**Register account** is on by default. The requested expiry defaults to 300 seconds and accepts 1 to 86400. Very short intervals cause frequent re-REGISTER requests. The registrar can negotiate another interval or require a minimum. The status bar shows the effective expiry when the engine reports it.

Turn registration off for direct calls or an IP-authenticated trunk. The connected account then shows **Registration disabled**, still uses its identity and routing for calls, and can be saved without a password.

**Incoming calls.** While registered, ZagSIP rings for any number or extension delivered to its SIP listener, so several numbers can share one registration. Anyone who can reach the listener may also send unsolicited calls. With registration disabled, incoming calls must match the SIP username.

## Connecting and recovering

On launch, ZagSIP restores the selected account and makes one connection attempt. To stop this, turn off **Settings → Connection → Connect automatically on launch**. The account then waits for **Connect**.

The status bar shows Connecting, Registering, Registered, Registration failed or Disconnected. After a failure it shows the reason with **Retry**, **Edit account** and **Open logs**. ZagSIP does not retry on its own, except after a lost [SIP outbound flow](#sip-signaling-nat).

**Disconnect** keeps the app offline for the rest of the session. ZagSIP tells you when a saved account cannot be read back because the profile is damaged or its credential is unavailable.

## Several accounts

In Settings:

- **+ New** adds an account without connecting it.
- **Duplicate** copies an account's settings and asks whether to copy its saved SIP and TURN passwords.
- **Delete** removes an account and its saved passwords after confirmation.

One account is **Selected** at a time and is the one used when you connect. The selection survives restarts. Renaming or deleting an account does not change its call history or SIP logs. Each entry records the account it belongs to and the name it had at the time.

You cannot delete the selected account during a call or pending dial. When idle, deleting it disconnects the engine and leaves no account selected. ZagSIP then stays offline until you select another one.

### Switching

Use the selector in the status bar, or **Switch to this** in Settings.

| Situation | What happens |
| --- | --- |
| Connected and idle | The new account is applied without restarting the app or engine. |
| Offline | The account is only selected. **Switch & connect** in Settings also connects. |
| During a call or pending dial | The switch is refused, and ZagSIP offers **Switch after calls**. |

A queued switch runs once every call has ended. ZagSIP never hangs up a call to switch. While a switch is queued:

- The status bar shows the queued account with **Cancel switch**. **Disconnect** also cancels it.
- New outbound dials are refused.
- Incoming calls can still ring and be answered on the current account. The switch waits for those too.
- Choosing another account replaces the queued one.

If a switch fails, the status bar says so and no account is applied. Dialing is refused until **Retry** or another switch succeeds.

## Calls

The **Workspace** has the dial pad and call controls beside the SIP inspector. During a call, a card above the number field shows the peer, a timer, the call state, the [negotiated encryption](#audio-encryption) and **Hang up**. Muting shows a crossed-out microphone and a red **Microphone muted** warning.

On the History, Settings and AI access tabs, a call bar with **Hang up** stays at the bottom during a call. It also flags a muted microphone.

Incoming calls offer **Answer** and **Decline** in the Workspace and the call bar. They request attention in the taskbar or dock, but ZagSIP does not take focus.

## SIP signaling NAT

**SIP signaling NAT** in the account editor keeps the path to your server open through a NAT. It is **Off** by default. **SIP outbound (RFC 5626)** asks the registrar for an outbound flow and requires **Register account**.

ZagSIP sends keep-alives only when the registrar answers with `Require: outbound`. A server that does not support RFC 5626 gets none.

| Transport | Keep-alive | Interval |
| --- | --- | --- |
| UDP | STUN Binding on the SIP socket | The registrar's `Flow-Timer`, otherwise 29 s |
| TCP, TLS | CRLFCRLF ping. A missing pong for 10 s closes the connection. | The registrar's `Flow-Timer`, otherwise 120 s, never below 20 s |

Each keep-alive goes out after 80–100% of the interval. The interval stays the same through every refresh. While connected, the editor shows the keep-alive in use.

- **Lost flow.** If a keep-alive fails or your public address changes, registration fails with `SIP outbound flow failed (...)`. The engine registers again by itself after 30–60 s, or longer after repeated failures. **Connect** retries at once.
- **Ending a flow.** Disconnecting, switching accounts or registering again first unregisters and then closes the old flow. The next registration waits for that, at most 4 s. During a call the old connections stay open, because closing them would drop the call.
- **What is sent.** REGISTER carries `Supported: gruu, outbound, path`, a `reg-id` and a `+sip.instance`, a random UUID saved with the account. It goes through the outbound proxy, or through the server when no proxy is set.

Not available: a manual keep-alive interval, keep-alives without SIP outbound, and a manual public Contact or Via address. Without SIP outbound, Contact and Via carry this device's local address, and Via includes `rport` so a server can still answer through the NAT. ZagSIP does not follow network changes, so reconnect after changing networks.

## Audio encryption

**Audio encryption** in the account editor is **Off** for new and existing accounts.

| Policy | What ZagSIP offers | If the other side does not accept SRTP |
| --- | --- | --- |
| **Off** | Plain RTP | Audio is not encrypted |
| **Optional SRTP** | Plain RTP profile with an SRTP key | The call continues with **unencrypted audio** |
| **Required SRTP** | SRTP only | The call is rejected or ended, and no audio is sent |

The policy is what you ask for, not proof of encryption. The call card and History show the result separately:

- **Signaling**: the transport of the call's SIP messages, for example `Signaling: TLS`.
- **Audio**: what was negotiated, for example `Audio: SRTP (AES_CM_128_HMAC_SHA1_80)` or `Audio: not encrypted`.

> **Use SRTP with TLS transport.** The SRTP key travels inside the SIP messages (SDES). Without TLS, anyone who can read the signaling can decrypt the audio.

ZagSIP always verifies the TLS server certificate. TLS and SDES protect each hop: your SIP server sees the key, and the other party's leg may not be encrypted. DTLS-SRTP is not supported.

## Media traversal

**Media traversal** in the account editor controls how the other party reaches your RTP audio. It is separate from the outbound proxy, which routes SIP requests, and from [SIP signaling NAT](#sip-signaling-nat), which maintains the signaling path.

| Mode | Server and credentials | What the other party receives |
| --- | --- | --- |
| **Off** | None. The default. | Local media address and port |
| **STUN** | STUN server over UDP, without authentication | The address and port reported by the server |
| **TURN** | TURN server, username and password, over UDP or TCP | A relay address for UDP media |
| **ICE** | STUN or TURN over UDP. Leave the STUN server blank for local candidates only. TURN needs a username and password. | Candidate addresses for connectivity checks with a compatible peer |

Enter the server as `host[:port]`, for example `turn.example.com:3478`, with brackets around IPv6 addresses. Enter credentials separately. `stuns:`, `turns:` and other URI parameters are not supported. ZagSIP configures no public server by default.

### Choosing between ICE and TURN

Choose **TURN** if media must go through a relay. ICE can connect without one:

- ICE gathers eligible local addresses, skipping loopback and link-local interfaces.
- STUN can add your address as seen by the server. TURN can add both that address and a relay address.
- If the server rejects an ICE allocation, the engine tries a plain binding request there.

### Slow or failing calls

Gathering happens during call setup. It can delay or prevent an INVITE even when SIP registration works:

- If a STUN or TURN server over UDP never replies, the call fails after about 40 seconds without sending an INVITE.
- ICE uses shorter timers. In a loopback test with a silent TURN server, the call failed after about 2 seconds.

Loopback tests cover synthetic media and signaling, including SIP outbound over UDP and TCP. Real NAT mappings, firewalls, TLS keep-alives, ICE peer negotiation and provider interoperability still need validation on your network.

## Passwords and saved files

**Windows** stores each account's SIP and TURN passwords in Windows Credential Manager, keyed to the profile directory and account ID. **Other platforms** keep passwords in memory only, so you must enter them again after a restart.

- `accounts.json` never contains passwords.
- A blank password field keeps the saved password. This applies to SIP and TURN passwords.
- Turning media traversal off keeps the saved TURN password for later use.
- A missing or unreadable password is reported for the account it belongs to.

The Windows profile directory is `%LOCALAPPDATA%/com.zagsip.desktop`.

### Upgrading from an older version

On first launch, a single `account-profile.json` profile and its password move into `accounts.json` as the selected account. The originals are removed only after the new ones are saved. If the move fails, they stay in place and ZagSIP tries again on the next launch.

ZagSIP does not read, rewrite or delete old plaintext accounts files. Enter the password once to move it to the protected store. Custom baresip configurations are preserved but can no longer be selected in Settings, and old executable, config-directory and control-port preferences are ignored.

## Text selection and copying

Drag to select text in an input field or in the inspector's raw SIP message. On macOS, use **Cmd** instead of **Ctrl**.

| Action | Shortcut |
| --- | --- |
| Copy | **Ctrl+C** |
| Select all | **Ctrl+A** or double-click |
| Adjust the selection | **Shift+Left/Right** |

The password field stays masked and cannot be copied.

## Current limits

- One account registers at a time. Other saved accounts cannot receive calls.
- One outbound conversation at a time. Incoming calls can still arrive, and the dialer prioritizes the ringing call.
- Audio uses the platform's default device.
- A fault in the native media stack closes ZagSIP, because the engine runs inside the app.
- After **Disconnect**, a SIP transport listener can remain open until you quit.
- Not available yet: multiple-line management, transfers, contacts, tray behavior, device selection, recording and AI voice streaming.
