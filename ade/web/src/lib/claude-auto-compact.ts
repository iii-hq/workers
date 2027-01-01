/**
 * Where a Claude Code chat compacts by itself when no Auto-compact size
 * applies to it (`claude_code.auto_compact` of the chat settings). Pure; the
 * row in Settings › Chat › Auto-compact draws it.
 */
export type ClaudeAutoCompact = 'default' | 'model_limit'

/** Null on a harness without it, where Claude Code decides. */
export function parseClaudeAutoCompact(
  settings: Record<string, unknown> | null | undefined,
): ClaudeAutoCompact | null {
  const raw = settings?.claude_code
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const value = (raw as Record<string, unknown>).auto_compact
  return value === 'default' || value === 'model_limit' ? value : null
}

export const CLAUDE_COMPACT_TITLE = 'Claude Code chats'
export const CLAUDE_COMPACT_HINT =
  'Models with a 1M window. Every message sends the whole chat again, so a long one uses your limit up faster. The 400k gives way to a size you set in Claude Code itself.'
export const CLAUDE_COMPACT_OPTIONS: readonly {
  value: ClaudeAutoCompact
  label: string
}[] = [
  { value: 'default', label: 'Compact at 400k' },
  { value: 'model_limit', label: "Only at the model's limit" },
]
