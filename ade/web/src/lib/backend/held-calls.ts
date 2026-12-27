import type { HeldCall } from './types'

/** Who takes the answer of a card about a call the harness holds itself. */
const HARNESS_LIMITS = 'harness::limits'

interface CardEntry {
  session_id?: string
  question_id?: string
  state?: string
  deliver_to?: string
  questions?: { header?: string }[]
  permission?: {
    tool_use_id?: string
    tool?: string
    plain?: string
    details?: { input?: string; truncated?: boolean }
    choices?: { label?: string; kind?: string }[]
  }
}

export type HeldCardsReply = { entries?: CardEntry[]; cursor?: string } | null

/** The call an open card of the harness's own asks about; null for any other
 *  card: a question of the agent's, or one that goes to another worker. */
export function heldCallOf(
  entry: CardEntry,
): { id: string; held: HeldCall } | null {
  const { session_id: sessionId, question_id: questionId, permission } = entry
  const id = permission?.tool_use_id
  if (entry.deliver_to !== HARNESS_LIMITS || entry.state !== 'open') return null
  const header = entry.questions?.[0]?.header
  const label = (kind: string) =>
    permission?.choices?.find((choice) => choice.kind === kind)?.label
  const allow = label('allow_once')
  const deny = label('deny')
  const functionId = permission?.tool
  if (!id || !sessionId || !questionId || !header || !allow || !deny) {
    return null
  }
  if (!functionId) return null
  const input = permission?.details?.input
  const always = label('allow_always')
  return {
    id,
    held: {
      sessionId,
      questionId,
      header,
      functionId,
      what: permission?.plain ?? `Call ${functionId}`,
      input: input ?? '',
      // A card that doesn't show what the call is given is not whole either.
      truncated:
        input === undefined || permission?.details?.truncated !== false,
      allow,
      deny,
      ...(always ? { always } : {}),
    },
  }
}
