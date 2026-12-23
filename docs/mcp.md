# AI access (MCP)

An assistant can place and control calls in the running desktop app through the MCP adapter in `mcp/`. Every tool uses the same state and validation as the UI.

> **Enabling AI access lets connected assistants act without asking you again.** It is off on every launch.

## Set up

You need a source checkout and Node.js 20.18+. The adapter is not included in the installers.

1. Run `npm ci` in the checkout.
2. Open **AI access** in ZagSIP and turn on **Allow AI access**.
3. Copy the generated configuration into your assistant. Keep ZagSIP open while you use it.

ZagSIP generates the configuration only when it finds both `mcp/index.ts` and the installed tsx loader. Otherwise it shows installation instructions. To write it yourself, use the discovery path shown in the app:

```json
{
  "mcpServers": {
    "zagsip": {
      "command": "node",
      "args": [
        "--import",
        "file:///absolute/path/to/ZagSIP/node_modules/tsx/dist/loader.mjs",
        "/absolute/path/to/ZagSIP/mcp/index.ts"
      ],
      "env": {
        "ZAGSIP_DISCOVERY": "/path/shown/in/the/desktop/mcp.json"
      }
    }
  }
}
```

The loader is a file URL so that Windows drive paths and spaces work. In the other Windows paths, use forward slashes or escaped backslashes. You can also run `npm run mcp` from the checkout with `ZAGSIP_DISCOVERY` set.

## Tools

| Purpose | Tools |
| --- | --- |
| Status and accounts | `get_status`, `list_sip_accounts`, `switch_sip_account` |
| Calls | `make_call`, `answer_call`, `end_call`, `set_hold`, `set_mute`, `send_dtmf` |
| Diagnostics | `get_sip_logs`, `get_call_history` |

Creating, editing and deleting accounts and changing passwords is only possible in the desktop.

## Calling on a specific account

Assistants address accounts by their stable ID, never by label.

1. **List.** `list_sip_accounts` returns each account's `id`, `label`, SIP `identity`, `hasCredential`, `mediaTraversal`, `mediaEncryption`, `hasTraversalCredential`, and `selected`/`active`/`pending` flags. It omits passwords, traversal servers and usernames, and custom header values.
2. **Switch.** `switch_sip_account { "accountId": "…", "mode": "ifIdle" }`. The result only acknowledges the request.
3. **Check.** `get_status` shows whether the switch succeeded.
4. **Dial.** `make_call { "target": "204", "accountId": "…" }` dials only if that account is active. Otherwise it fails without switching or using another line.

### Switch modes

- `ifIdle`, the default, refuses during a call or pending dial.
- `afterCallsEnd` queues the switch until every call ends. The queued account shows as `pendingAccountId` until it is applied, replaced or canceled.
- While offline, the account is only selected unless you pass `"connect": true`.
- Switching to the active account cancels a queued switch. Repeating a request for the same account is safe.

### Status fields

| Field | Answers |
| --- | --- |
| `selectedAccountId`, `activeAccountId`, `pendingAccountId` | Which account is in which state? |
| `accountSwitch` | Is a switch `idle`, `queued`, `switching` or `failed`? Includes the target `accountId` and `error`. |
| `accountApply` | Did the engine apply the account? |
| `registrationState` | Did the registrar accept it? Includes `effectiveExpirySeconds`, and `sipOutbound` with the negotiated keep-alive (`negotiated`, `transport`, `keepAlive`, `intervalSeconds`, `flowTimer`). |

See [status compatibility](architecture.md#registration-and-status-compatibility) for the older `registration`, `registrationReason` and `accountPending` fields.

`mediaEncryption` is the account's policy. A call's `mediaSecurity` shows what was negotiated.

## Safeguards and limits

- The bridge listens on a random loopback port and requires a random bearer token, which is stored in the discovery file. Treat that file as a secret.
- It rejects requests from browser origins and restricts remote operations. The adapter refuses non-loopback discovery and redirects.
- Turning AI access off immediately denies queued and later tool calls.
- Requests are recorded in diagnostics.
- A timeout is ambiguous: the action may have happened. Check the state before retrying.
- Calls use the local microphone and speakers. An AI model gets no voice or audio stream.
