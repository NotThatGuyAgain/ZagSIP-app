import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { z } from "zod";

type Dispatch = (
  method: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;
export function createServer(dispatch: Dispatch) {
  const server = new McpServer({ name: "zagsip", version: "0.1.0" });
  const callId = z
    .string()
    .min(1)
    .optional()
    .describe(
      "Call ID from get_status. Omit to use currentCallId, shared with desktop selection.",
    );
  const execute = (method: string) => async (args: Record<string, unknown>) => {
    try {
      return {
        content: [
          {
            type: "text" as const,
            text: JSON.stringify(await dispatch(method, args), null, 2),
          },
        ],
      };
    } catch (error) {
      return {
        isError: true,
        content: [
          {
            type: "text" as const,
            text: error instanceof Error ? error.message : String(error),
          },
        ],
      };
    }
  };
  const read = {
    readOnlyHint: true,
    destructiveHint: false,
    idempotentHint: true,
    openWorldHint: false,
  };
  const action = {
    readOnlyHint: false,
    destructiveHint: false,
    idempotentHint: false,
    openWorldHint: true,
  };
  const accountId = z
    .string()
    .min(1)
    .max(128)
    .describe("Stable account ID from list_sip_accounts, not its label.");
  server.registerTool(
    "get_status",
    {
      description:
        "Read native engine, typed registrationState and accountApply outcomes, and current calls. selectedAccountId is the account chosen for use, activeAccountId the account applied in the engine (null while offline, switching, or after a failed switch), and pendingAccountId a switch queued until calls end. accountSwitch.state is idle, queued, switching, or failed (with accountId, and error on failure). A connected account with registration disabled reports registrationState.state=disabled. A registered account may report registrationState.effectiveExpirySeconds, and, when it requested SIP outbound (RFC 5626), registrationState.sipOutbound with negotiated, transport, keepAlive (stun or crlf), intervalSeconds and flowTimer. Legacy registration, registrationReason, and accountPending fields remain available. Requires AI access enabled in the desktop.",
      inputSchema: {},
      annotations: read,
    },
    execute("status"),
  );
  server.registerTool(
    "list_sip_accounts",
    {
      description:
        "List saved SIP accounts by stable ID with local label, SIP identity, credential availability, media traversal mode (off, stun, turn, or ice) with TURN credential availability, audio encryption policy (mediaEncryption: off, optional, or required SRTP; a call's mediaSecurity shows what was negotiated), and selected/active/pending state. Passwords, TURN servers and usernames, and custom header values are never returned.",
      inputSchema: {},
      annotations: read,
    },
    execute("listAccounts"),
  );
  server.registerTool(
    "switch_sip_account",
    {
      description:
        "Make a saved SIP account active, replacing the current registration without restarting. Returns switch: applied, queued, selected, connected, or unchanged. Applying the account and the registrar accepting it are separate outcomes: check accountApply and registrationState in get_status. Repeating a request for the same target is safe; after a timeout, inspect get_status instead of retrying. Switching to the active account withdraws a queued switch. Never hangs up calls.",
      inputSchema: {
        accountId,
        mode: z
          .enum(["ifIdle", "afterCallsEnd"])
          .optional()
          .describe(
            "ifIdle (default) refuses while calls or a dial are in progress; afterCallsEnd queues the switch until every call ends and blocks new dials meanwhile.",
          ),
        connect: z
          .boolean()
          .optional()
          .describe(
            "When the engine is offline, also connect with the account. Default false: only select it.",
          ),
      },
      annotations: { ...action, idempotentHint: true },
    },
    execute("switchAccount"),
  );
  server.registerTool(
    "make_call",
    {
      description:
        "Place a real outbound call using the local microphone and speakers. Engine acknowledgment is not call completion; poll get_status. Do not retry automatically after a timeout.",
      inputSchema: {
        target: z
          .string()
          .min(1)
          .max(512)
          .describe("Phone number, extension, or sip:user@domain"),
        accountId: accountId
          .optional()
          .describe(
            "Require this account to be active. A different active account fails the call instead of switching or dialing on another line.",
          ),
      },
      annotations: action,
    },
    execute("dial"),
  );
  server.registerTool(
    "answer_call",
    {
      description:
        "Answer an incoming ringing call on the local audio devices.",
      inputSchema: { callId },
      annotations: action,
    },
    execute("answer"),
  );
  server.registerTool(
    "end_call",
    {
      description: "Hang up or decline a current call.",
      inputSchema: { callId },
      annotations: { ...action, destructiveHint: true },
    },
    execute("hangup"),
  );
  server.registerTool(
    "set_hold",
    {
      description: "Hold or resume an established call.",
      inputSchema: { callId, held: z.boolean() },
      annotations: action,
    },
    execute("hold"),
  );
  server.registerTool(
    "set_mute",
    {
      description:
        "Mute or unmute the local microphone for an established call.",
      inputSchema: { callId, muted: z.boolean() },
      annotations: action,
    },
    execute("mute"),
  );
  server.registerTool(
    "send_dtmf",
    {
      description: "Send keypad tones to an established call.",
      inputSchema: { callId, digits: z.string().regex(/^[0-9*#ABCD]{1,32}$/) },
      annotations: action,
    },
    execute("dtmf"),
  );
  server.registerTool(
    "get_sip_logs",
    {
      description:
        "Read bounded sanitized SIP traces, oldest first within the latest matching messages. Authentication headers are redacted; phone numbers and message bodies remain.",
      inputSchema: {
        query: z.string().max(512).optional(),
        callId: z
          .string()
          .max(512)
          .optional()
          .describe("Case-insensitive SIP Call-ID substring"),
        direction: z
          .enum(["all", "inbound", "outbound", "unknown", "system"])
          .optional(),
        limit: z.number().int().min(1).max(1000).optional(),
      },
      annotations: read,
    },
    execute("logs"),
  );
  server.registerTool(
    "get_call_history",
    {
      description: "Read this desktop session’s call history and active calls.",
      inputSchema: {},
      annotations: read,
    },
    execute("history"),
  );
  return server;
}
