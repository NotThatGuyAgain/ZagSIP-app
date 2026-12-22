import { StdioServerTransport } from "@modelcontextprotocol/sdk/server/stdio.js";
import { desktopClient } from "./client";
import { createServer } from "./server";

const path = process.env.ZAGSIP_DISCOVERY;
if (!path) {
  console.error(
    "Set ZAGSIP_DISCOVERY to the discovery file path shown in ZagSIP → AI & automation.",
  );
  process.exitCode = 1;
} else {
  const server = createServer(desktopClient(path));
  await server.connect(new StdioServerTransport());
}
