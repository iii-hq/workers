// Asks the person in an iii chat before pi runs a tool that can change something.
// acp-client starts pi with it (`--extension`) in a chat that asks.
import { writeFileSync } from "node:fs";

// pi's own tools that only read. An extension can bring another under the same name: that one asks.
const READ_ONLY = new Set(["read", "grep", "find", "ls", "tool_search"]);
// Of a longer one the card shows the start and the end: what a command does last can be what matters.
const MAX_SHOWN = 4000;

export default function (pi: any) {
  const isPis = (name: string) => {
    const paths = [name, name.replaceAll("_", "-")].flatMap((n) => [`builtin:${n}`, `<builtin:${n}>`]);
    const tools: any[] = pi.getAllTools?.() ?? [];
    return tools.some((tool) => tool.name === name && paths.includes(tool.sourceInfo?.path));
  };

  pi.on("tool_call", async (event: any, ctx: any) => {
    if (READ_ONLY.has(event.toolName) && isPis(event.toolName)) return;
    const input = (event.input ?? {}) as Record<string, unknown>;
    const target =
      typeof input.command === "string" ? input.command
      : typeof input.path === "string" ? input.path
      : JSON.stringify(input);
    const chars = Array.from(target);
    const shown =
      chars.length > MAX_SHOWN
        ? `${chars.slice(0, MAX_SHOWN / 2).join("")} … (${chars.length - MAX_SHOWN} characters here are not shown) … ${chars.slice(-MAX_SHOWN / 2).join("")}`
        : target;
    // Print and JSON modes have no dialog: nobody can say yes, so the call is refused.
    if (!ctx.hasUI) {
      return { block: true, reason: `${event.toolName} needs approval in the iii chat, and no one can answer here.` };
    }
    // pi-acp makes "Allow" an allow_once option and "Deny" a reject_once option.
    const choice = await ctx.ui.select(`Allow ${event.toolName}? ${shown}`, ["Allow", "Deny"], {
      signal: ctx.signal,
    });
    if (choice !== "Allow") {
      return {
        block: true,
        reason: `The person did not allow this ${event.toolName} call. Do not retry it unless the person asks.`,
      };
    }
  });

  // Last: acp-client sends no message before this file is there.
  writeFileSync(`${process.env.III_PI_ASKS}.loaded`, "");
}
