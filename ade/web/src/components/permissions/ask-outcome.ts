/** What became of a card of `harness::ask`, in the words of its row. */
import type { AskAnswer, AskEntry } from '@/lib/backend/ask-entries'
import { askWords } from './needs-you'

export type OutcomeGlyph =
  | 'allowed'
  | 'always'
  | 'denied'
  | 'answered'
  | 'skipped'
  | 'withdrawn'
  | 'expired'
  | 'elsewhere'
  | 'sending'

export interface AskOutcomeWords {
  glyph: OutcomeGlyph
  title: string
  /** What it was about. */
  detail: string
  /** Under the row, without opening it: the person's reason or answer, or why
   *  nobody's answer counted. */
  note?: string
}

/** An answer as the person gave it. */
export function answerWords(answer: AskAnswer): string {
  if (answer.skipped) return 'Skipped: the agent decides this one.'
  return [...(answer.choices ?? []), answer.choice, answer.other]
    .filter(Boolean)
    .join(', ')
}

const CHANNELS: Readonly<Record<string, string>> = {
  kanban: 'Answered from the board.',
  notification: 'Answered from a notification.',
  'control-plane': 'Answered from another app.',
  message: 'Your next message was the answer.',
}

/** Where an answer came from, when it was not a card in a chat. */
export function answeredWhere(entry: AskEntry): string | null {
  return CHANNELS[entry.by?.channel ?? ''] ?? null
}

function withdrawn(entry: AskEntry, detail: string): AskOutcomeWords {
  const { reason, detail: how } = entry.withdraw ?? { reason: '' }
  if (reason === 'answered_in_terminal')
    return {
      glyph: 'elsewhere',
      title: 'Answered elsewhere',
      detail,
      note: how
        ? `It was ${how} in the terminal.`
        : 'It was answered in the terminal.',
    }
  if (reason === 'expired')
    return {
      glyph: 'expired',
      title: 'Expired',
      detail,
      note: 'The agent no longer waited, so it went on without an answer.',
    }
  return {
    glyph: 'withdrawn',
    title:
      reason === 'turn_stopped'
        ? 'Stopped before an answer'
        : 'Withdrawn by the agent',
    detail,
    ...(reason === 'hook_gone'
      ? {
          note: 'The agent stopped asking. If it still needs to, it asks again.',
        }
      : {}),
  }
}

/** A settled card. `null` while it waits for an answer. */
export function askOutcome(entry: AskEntry): AskOutcomeWords | null {
  const { state, answers, permission, heldMessage, questions } = entry
  if (state === 'open' || state === 'expired') return null
  const words = askWords(entry)
  const detail = permission || heldMessage || entry.trust ? words.title : ''
  const about = detail || questions.map((q) => q.header).join(' · ')
  if (state === 'answering')
    return { glyph: 'sending', title: 'Sending your answer', detail: about }
  if (state === 'withdrawn') return withdrawn(entry, about)
  const answer = answers?.[0]
  if (entry.outcome === 'expired_default')
    return {
      glyph: 'expired',
      title: 'Expired',
      detail: about,
      note: `Nobody answered in time${answer ? `, so the agent went on with “${answerWords(answer)}”` : ''}.`,
    }
  if (state === 'dismissed')
    return { glyph: 'skipped', title: 'Left to the agent', detail: about }
  const choices = [
    ...(permission?.choices ?? []),
    ...(heldMessage?.choices ?? []),
  ]
  if (choices.length > 0 && answer) {
    const kind = choices.find((choice) => choice.label === answer.choice)?.kind
    switch (kind) {
      case 'allow_once':
        return { glyph: 'allowed', title: 'Allowed once', detail: about }
      case 'deliver':
        return { glyph: 'allowed', title: 'Delivered', detail: about }
      case 'allow_always':
      case 'deliver_always':
        return {
          glyph: 'always',
          // The label says for how long: "Allow for this conversation".
          title:
            kind === 'allow_always' ? 'Always allowed' : 'Always delivered',
          detail: about,
          note: answer.choice,
        }
      case 'decline':
        return { glyph: 'denied', title: 'Declined', detail: about }
      default:
        // Words in the place of a choice are a denial with its reason.
        return {
          glyph: 'denied',
          title: 'Denied',
          detail: about,
          ...(answer.other ? { note: answer.other } : {}),
        }
    }
  }
  if (!answers || answers.length === 0)
    return { glyph: 'answered', title: 'Answered', detail: about }
  if (answers.every((given) => given.skipped))
    return { glyph: 'skipped', title: 'Skipped', detail: about }
  return {
    glyph: 'answered',
    title: 'You answered',
    detail: about,
    ...(answers.length === 1 ? { note: answerWords(answers[0]) } : {}),
  }
}
