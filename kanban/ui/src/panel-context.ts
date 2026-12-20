/** The ticket a panel context asks to open (`{ ticket: <id> }`, sent by the local control plane), or null. */
export function contextTicket(context: unknown): string | null {
  if (!context || typeof context !== 'object') return null
  const value = (context as { ticket?: unknown }).ticket
  return typeof value === 'string' && value.trim() ? value.trim() : null
}
