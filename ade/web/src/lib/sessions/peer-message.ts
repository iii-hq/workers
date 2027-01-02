/**
 * The words of a message that another chat's agent sent with `harness::tell`,
 * without the line the harness puts before them for the agent that reads it
 * (tech-specs/2026-12-agent-messages). Null for anything else.
 */
export function peerMessageText(
  text: string,
  { origin, sender }: { origin?: unknown; sender?: unknown },
): string | null {
  const told = (value: unknown, field: string) =>
    typeof value === 'object' &&
    value !== null &&
    Boolean((value as Record<string, unknown>)[field])
  if (!told(origin, 'peer_message') && !told(sender, 'message_id')) return null
  return text.replace(/^\[notification\] Message from [^\n]*\n\n/, '')
}
