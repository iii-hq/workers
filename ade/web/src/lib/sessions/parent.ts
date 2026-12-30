/** The parent a session's metadata names, the link the archive's tree walk
 * follows: `parent_session_id`, else `side_chat_of` (non-empty strings). */
export function parentSessionIdOf(
  metadata: Readonly<Record<string, unknown>> | null | undefined,
): string | undefined {
  for (const key of ['parent_session_id', 'side_chat_of']) {
    const value = metadata?.[key]
    if (typeof value === 'string' && value.length > 0) return value
  }
  return undefined
}
