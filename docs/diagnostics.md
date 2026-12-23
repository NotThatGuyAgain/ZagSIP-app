# Diagnostics

- [SIP inspector](#sip-inspector)
- [Exports](#exports)
- [Storage and retention](#storage-and-retention)
- [What is redacted](#what-is-redacted)

SIP headers and text bodies are captured. Audio is not. Phone numbers, IP addresses, SDP and message bodies stay visible, so **review exports before sharing them**.

## SIP inspector

The inspector shows inbound and outbound **SIP traffic** by default. Filter by Call-ID or full text, or change the view:

| View | Shows |
| --- | --- |
| **SIP** | Inbound and outbound SIP messages. The default. |
| **Outbound**, **Inbound** | One direction only |
| **Events** | App diagnostics |
| **Unknown** | Traffic without a known direction |
| **All** | Everything |

Inbound labels are blue and outbound labels are green. Response summaries are neutral for 1xx, green for 2xx, amber for 3xx and red for 4xx–6xx.

**Clear** clears only the inspector's memory. Log files on disk and saved call captures remain.

## Exports

### JSON

Choose **Export JSON** in SIP Traffic or Call History. SIP Traffic exports follow the selected filters.

Each SIP message includes:

- `source` and `destination`: the observed sockets (IP and port). The local socket is `source` for outbound messages and `destination` for inbound ones. IPv6 link-local addresses omit the scope ID.
- `capturedAtUs`: the capture time in Unix epoch microseconds.
- `time`: the same instant in RFC 3339, to the millisecond.

Older entries omit metadata that was not recorded. JSONL log files and MCP responses use the same fields.

### PCAP

**Export PCAP** writes a Wireshark `.pcapng` file.

- On the current call or a History row, it exports the stored messages for that exact Call-ID.
- In **SIP Traffic**, it exports the rolling session log with the current Call-ID, text and direction filters. Clear the filters to include standalone REGISTER and OPTIONS traffic.

App events are excluded. If no packets match, ZagSIP says so and leaves the destination unchanged.

The file is a reconstruction, not a byte-exact capture:

- Packets contain the redacted SIP text, including readable SIP from TLS connections.
- ZagSIP rebuilds the Ethernet, IP and UDP headers. Packet comments name the original transport (TCP, TLS, WS or WSS).
- Missing or incompatible sockets use the placeholders `192.0.2.1:5060` (local) and `192.0.2.2:5060` (remote), and are marked as such.
- Packets keep capture order and microsecond timestamps. Older entries fall back to the log time.
- A message too large for one UDP datagram cannot be exported this way. Use JSON.

## Storage and retention

**Settings → Diagnostics** shows disk use and sets the limits. Saving applies them immediately and removes older history and captures. Cleanup also runs on launch and after calls end. Live calls are exempt.

| Limit | Default | Range |
| --- | --- | --- |
| Age of ended calls | 30 days | 1–3,650 days |
| Number of ended calls | 1,000 | 1–10,000 |
| RTP files, oldest removed first | 1,000 MB | 1–100,000 MB |

This version does not record audio, so the RTP limit has nothing to remove yet.

### Call captures

`captures.db` in the profile stores each call's SIP traffic by Call-ID, including re-INVITEs and in-dialog requests. On upgrade, ZagSIP imports `call-history.json` once and removes the file after the import succeeds. Calls from before the upgrade have no SIP messages.

If storage fails, a banner appears, calling keeps working and ZagSIP retries every second. If another instance owns the database, close it and restart ZagSIP. Calls made while storage is unavailable may exist only in memory. A failed RTP cleanup stays visible until a later cleanup succeeds.

### Rolling log

The session log holds the latest 1,000 entries. Its JSONL files rotate at 5 MiB with two archives, and messages or lines are capped at 128 KiB. Settings shows the log directory. Disk logging errors appear in the inspector.

Standalone REGISTER and OPTIONS traffic goes only to this log. Two limits protect against floods:

- While an INVITE waits for its call event, ZagSIP keeps the first 32 messages for that Call-ID. These reservations expire after 10 minutes, and only the newest 256 are kept.
- Queued messages are bounded by memory. Excess messages are dropped with a warning, and messages of live calls are kept first.

## What is redacted

ZagSIP redacts each SIP message once, before it reaches the engine queue, application state, disk, MCP responses or exports.

| Header | Kept | Hidden |
| --- | --- | --- |
| `WWW-Authenticate`, `Proxy-Authenticate` | Public challenge parameters | Credential parameters |
| `Authorization`, `Proxy-Authorization` (Digest) | username, realm, nonce, URI, algorithm, qop, nc, opaque | `response`, `cnonce`, `auts` and other credential parameters |
| `Authorization`, `Proxy-Authorization` (other schemes, such as Bearer and Basic) | — | The whole credential |
| `Authentication-Info` | nextnonce, qop, nc | `rspauth` and other credential parameters |

Passwords are also hidden in SIP and traversal URIs, ICE session passwords, and password assignments, including STUN, TURN and JSON keys.

SRTP keys in SDP are hidden too. A well-formed `a=crypto` line keeps its tag, cipher suite, lifetime and MKI. Otherwise its whole value is hidden, as are `k=` and `a=key-mgmt` values.

When a message is unclear, ZagSIP hides more:

- **Malformed or repeated parameters** in an authentication header hide its whole value. Folded headers are read as one value.
- **A password inside a public parameter** hides that whole parameter value, even when disguised with quoted escapes.
- **Quoted passwords can span lines**, including text that looks like another header. ZagSIP checks boundaries before replacing any text, so a header inside a password cannot supply a Call-ID or method.
- **Crossing credential boundaries** that leave the end of a value ambiguous hide the whole message.
- **Escape or C1 control characters** that remain after terminal colors are removed turn the whole message into `[REDACTED]`. Terminal colors are SGR codes: `ESC [`, digits and semicolons, then `m`.

A fully hidden message keeps its direction, transport, sockets and capture time. Its text, summary, Call-ID and method are not kept.
