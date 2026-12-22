# Security policy

## Report a vulnerability

Do not open a public issue or pull request for a security problem. Use **Report a vulnerability** on the repository's [Security tab](https://github.com/NotThatGuyAgain/ZagSIP-app/security). Only the maintainers can see the report.

Include the ZagSIP version, your operating system, the steps to reproduce, and what an attacker could gain. Remove passwords, phone numbers and real SIP traffic from logs and captures before you attach them. ZagSIP redacts credentials in its exports, but phone numbers, addresses and message bodies stay visible.

## Supported versions

Only the latest release gets security fixes.

## In scope

- Memory errors or crashes caused by SIP, SDP, RTP, STUN or TURN traffic
- Passwords or digest credentials that appear in logs, exports, saved files or MCP responses
- Access to the local MCP bridge without its token, or while AI access is off
- TLS certificate checks that can be bypassed
- Problems in the build, packaging or release process

Report problems in [baresip](https://github.com/baresip/baresip) or [libre](https://github.com/baresip/re) to those projects as well. Tell us too, because ZagSIP links pinned versions into the app.

## Known limits

These are documented behavior, not vulnerabilities:

- Release packages have no publisher signature. Check the SHA-256 file beside each download.
- While registered, ZagSIP rings for any call that reaches its SIP listener.
- Passwords are saved only on Windows, in Credential Manager. Other platforms keep them in memory.
- Enabling AI access lets a connected assistant place and control calls without asking again.
