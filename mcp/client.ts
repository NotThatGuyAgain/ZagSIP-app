import { readFile } from "node:fs/promises";
import { z } from "zod";

const discoverySchema = z.object({
  url: z
    .string()
    .url()
    .refine((value) => {
      const url = new URL(value);
      return (
        url.protocol === "http:" &&
        url.hostname === "127.0.0.1" &&
        url.pathname === "/dispatch" &&
        !url.username &&
        !url.password
      );
    }, "Discovery must point to the local desktop listener"),
  token: z.string().min(32),
});

/** This adapter never owns call state; the running desktop owns every action. */
export function desktopClient(discoveryPath: string) {
  return async (
    method: string,
    args: Record<string, unknown> = {},
  ): Promise<unknown> => {
    let discovery;
    try {
      discovery = discoverySchema.parse(
        JSON.parse(await readFile(discoveryPath, "utf8")),
      );
    } catch {
      throw new Error(
        "Cannot read valid ZagSIP discovery. Open the desktop app and set ZAGSIP_DISCOVERY to its discovery path.",
      );
    }
    let response: Response;
    try {
      response = await fetch(discovery.url, {
        method: "POST",
        redirect: "error",
        signal: AbortSignal.timeout(7000),
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${discovery.token}`,
        },
        body: JSON.stringify({ method, args }),
      });
    } catch {
      throw new Error(
        "Desktop did not respond. The action may have occurred; check the desktop call state before retrying.",
      );
    }
    const body = (await response.json()) as {
      result?: unknown;
      error?: string;
    };
    if (!response.ok || body.error)
      throw new Error(body.error || `Desktop returned HTTP ${response.status}`);
    return body.result;
  };
}
