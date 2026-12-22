# ZagSIP product improvements

Status: implemented on `native-slint-ui` (2026-10-21). Acceptance checks 1-8 are
covered by automated tests or native smoke snapshots, listed under
Implementation. Not yet confirmed in the user's own session with their SIP
account.

## Confirmed audience and purpose

ZagSIP is for the user and their colleague to use as a SIP client for testing calls.

## Reported problems

- The user finds the visual design lacking. Their example shows the SIP inspector
  with a wide navigation area and a large empty message panel.
- The user reports that the SIP account is not remembered, or at least that the
  application does not connect automatically. Account restoration and automatic
  connection are separate behaviors; which failed in their session is unverified.

## Confirmed direction

- Use a compact, polished desktop interface that makes calling and inspecting SIP
  traffic easy to move between.
- Restore the saved SIP account when reopening the application.
- Connect automatically on launch by default, with an option to disable this.
- Clearly show connecting, registered, and failed states, with an explicit retry
  action when connection or registration fails.
- Show calling and SIP inspection together in the main workspace. Keep compact
  call controls visible beside the message list and raw message details. History,
  settings, and AI access are secondary destinations.
- Use the Side dialer layout: a persistent keypad and call controls beside the SIP
  inspector, following the selected visual draft's compact spacing and styling.
- Make one connection attempt on startup. If it fails, show the reason and provide
  Retry and Edit account actions; further retries are controlled by the user.
- An explicit Disconnect keeps the application offline for the rest of the
  session, until the user chooses to connect. The automatic-connection preference
  controls the next launch.
- Distinguish a disconnected inspector, a connected inspector waiting for
  traffic, and filters with no matches. Explain each state and offer a relevant
  action such as Connect or Reset filters.

## Current implementation findings

These are code inspection findings, not a reproduction of the user's session.

- Startup restores profile fields into Settings, leaves the password input blank,
  and shows whether a password is saved. The startup path has no automatic
  connection preference or scheduled connection attempt.
- The Phone account label uses live runtime account state. It can show "No account
  configured" while Settings contains restored account fields.
- Existing coverage checks profile persistence and password preservation. A
  close/reopen regression check is needed for the agreed startup behavior.

See `native/src/desktop.rs`, `native/src/account.rs`, `native/src/runtime.rs`,
`native/ui/app.slint`, and `native/tests/account.rs` for the inspected behavior.

## Acceptance checks

1. Save a valid SIP account, close ZagSIP, and reopen it. The account fields and
   saved password remain usable without re-entering credentials. The workspace
   identifies the saved account even before registration completes.
2. With automatic connection enabled (the default), startup makes one connection
   attempt with the saved account. A successful registration shows Registered.
   Merely starting the engine does not count as successful registration.
3. Disable automatic connection and relaunch. The preference remains disabled,
   the saved account is visible, and connection waits for the user's action.
4. A failed startup attempt leaves ZagSIP open with an understandable reason,
   Retry, and Edit account. Further connection attempts are user-controlled.
5. Disconnect keeps the current session offline until Connect is chosen. On the
   next launch, the saved automatic-connection preference applies again.
6. The workspace follows the Side dialer design. Calling, mute, hold/resume, DTMF,
   and SIP message inspection remain usable. Hang up remains accessible when
   another destination, such as Settings, is open during a call.
7. The message list and raw details remain readable at the existing minimum and
   preferred desktop window sizes. Existing inspector filtering, copying, and
   export behavior remain available.
8. An inspector without messages explains whether connection is needed, traffic
   has not arrived yet, or filters have no matches. Connect or Reset filters is
   available where relevant.

Use isolated restart/profile regression coverage and the existing engine fixture
to verify startup behavior without depending on personal SIP credentials. Native
visual smoke checks should verify the workspace and connection/empty states.

The reported loss of account details remains unverified in the user's session;
implementation must distinguish a persistence failure from misleading UI state.

## Visual exploration

A local interactive design draft is available at
`artifacts/design/zagsip-workspace-draft.html` (ignored output, not product code).
It uses sample data to compare Side dialer and Call strip layouts and preview
registration, disconnection, and inspector empty states. The user selected
Side dialer and accepted the differentiated empty states. Actual SIP behavior is
unchanged by the draft.

## Evidence

The audience and reported problems come from the product improvement interview.
The screenshot is an example of the current design, not an approved replacement.

## Implementation

- Startup: `Runtime::startup` (`native/src/runtime.rs`) makes one connection
  attempt when automatic connection is on (default) and an account is saved.
  The preference is stored in `preferences.json` in the profile directory.
- Saved account identity: the snapshot account is set from the saved profile at
  launch and after offline saves, so the status bar shows it before
  registration. A damaged profile or a missing `account/accounts` file is
  reported as a connection error with Edit account, rather than looking like
  "no account" (`account::saved`).
- Status: the status bar badge shows Connecting, Registering, Registered,
  Registration failed, Account update failed, Connection failed, or
  Disconnected. A REGISTER failure keeps the registrar's reason
  (`Snapshot.registrationReason`). Retry reconnects when offline, or
  re-registers through the `register` operation when connected.
- Workspace: Side dialer layout in `native/ui/app.slint`. Tabs: Workspace,
  History, Settings, AI access. On secondary tabs during a call, a call bar with
  Hang up stays at the bottom.
- Inspector empty states: no account, offline (Connect), connecting, failed
  registration, connected without traffic, and filters with no matches (Reset
  filters).

Verification:

- Checks 1-5: `native/tests/runtime.rs` close/reopen tests against the engine
  fixture (restore + single attempt, disabled preference, no account, damaged
  account, registration failure with manual retry, Disconnect stays offline).
- Checks 6-8: `npm run test:desktop -- --fixture-engine ...` drives the UI at
  1060x720 and 920x640 and captures workspace, call, settings-during-call,
  no-account, offline, no-match, and connection-failed snapshots.

The fixture's `register-fail.test` registrar simulates a REGISTER timeout. Real
provider behavior (actual failure reasons, registration timing) still needs a
check with the user's account.
