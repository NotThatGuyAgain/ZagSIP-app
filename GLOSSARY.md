# ZagSIP

A SIP client used by two colleagues to test calls and inspect SIP traffic.

## Language

**SIP account**:
The SIP identity, credentials, and registration settings used for test calls.
Saving a SIP account is separate from successfully registering it.

**Identity domain**:
The domain in a SIP account's address `sip:username@domain`. It defaults to the
server when no other domain is entered.

**Server**:
The host that receives a SIP account's REGISTER and INVITE requests. An outbound
proxy, when set, receives them instead.

**Audio encryption policy**:
Whether a SIP account offers or requires SRTP for call audio. It is a request.
What a call negotiated is shown on the call.

**Registration**:
The SIP registrar's acceptance of the client's registration for a SIP account.
A saved account alone does not establish registration.

**Automatic connection**:
The startup behavior that restores the saved SIP account and attempts to register
it without a manual Connect action. The user can disable this behavior.

**Workspace**:
The main screen where call controls, captured SIP messages, and the selected
message's raw contents are available together.

**Current call**:
The live call targeted by the Workspace's call controls and by an assistant
when it does not name a particular call.

**Pending dial**:
An outbound call request whose signaling has not yet confirmed a call or a
failure. The request remains pending even when the engine acknowledges it.

**Selected account**:
The saved SIP account chosen for use. It persists across restart and is the
account the next connection applies.

**Active account**:
The SIP account applied in the running engine, and the only one calls can be
placed on. None is active while offline, during a switch, or after a failed
switch.

**Pending account switch**:
A switch to another saved SIP account that waits until every call and pending
dial has ended. It stays visible until it is applied, replaced, canceled, or
fails.
