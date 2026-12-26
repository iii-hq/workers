/**
 * Several questions an agent asks at once, answered together: what the person said to each, and what is sent. Free of React.
 */

import { useState } from 'react'
import type { AskedQuestion, AttentionAction, AttentionItem } from './types'

/** What the person said to one question so far. What they wrote stays when they pick something else. */
export interface Given {
  picked: string[]
  /** Something else: their own words count. */
  own: boolean
  text: string
  /** The agent decides this one. */
  skipped: boolean
}

export const NOTHING: Given = { picked: [], own: false, text: '', skipped: false }
export const SKIPPED = 'Skipped'
/** What is said when every one of them was. */
export const LEFT = 'Left to the agent'
/** What the work does then, on its row. */
export const LEFT_WHAT = 'an agent is on it'

export const allLeft = (given: readonly Given[]): boolean => given.length > 0 && given.every((g) => g.skipped)

/** The questions of an action that answers several at once. */
export function questionsOf(action: AttentionAction | null | undefined): AskedQuestion[] | null {
  const asked = action?.input?.type === 'questions' ? action.input.questions : null
  return asked && asked.length > 0 ? asked : null
}

/** The action of an item that answers its questions, when they are several. */
export const severalOf = (item: Pick<AttentionItem, 'actions'>): AttentionAction | null => item.actions.find((a) => questionsOf(a)) ?? null

const wordsOf = (q: AskedQuestion, g: Given): string[] => {
  const text = g.own || !q.options?.length ? g.text.trim() : ''
  return text ? [...g.picked, text] : g.picked
}

/** The answer in words, empty while there is none. */
export function said(q: AskedQuestion, g: Given): string {
  return g.skipped ? SKIPPED : wordsOf(q, g).join(', ')
}

/** One choice at a time, or any that apply. */
export function pick(q: AskedQuestion, g: Given, label: string): Given {
  if (!q.multiple) return { ...g, picked: [label], own: false }
  const on = g.picked.includes(label)
  // In the order they were offered, as the agent reads them.
  return { ...g, picked: (q.options ?? []).map((o) => o.label).filter((l) => (l === label ? !on : g.picked.includes(l))) }
}

export function pickOwn(q: AskedQuestion, g: Given): Given {
  return q.multiple ? { ...g, own: !g.own } : { ...g, picked: [], own: true }
}

/** Writing is choosing it. */
export function write(q: AskedQuestion, g: Given, text: string): Given {
  return { ...g, text, own: g.own || text !== '', picked: q.multiple ? g.picked : [] }
}

/** The questions with no answer yet but the one that is open, from it on and around. */
export function leftFrom(asked: readonly AskedQuestion[], given: readonly Given[], open: number): number[] {
  return asked.map((_, i) => (open + i) % asked.length).filter((i) => i !== open && !said(asked[i], given[i]))
}

/** What goes to the machine, one for each in order: null leaves that one to the agent. */
export function answersOfAll(asked: readonly AskedQuestion[], given: readonly Given[]): { answers: (string | string[] | null)[] } {
  return {
    answers: asked.map((q, i) => {
      if (given[i].skipped) return null
      const words = wordsOf(q, given[i])
      return q.multiple ? words : words[0]
    }),
  }
}

/** The sentence that asks, and what the agent says after it. */
export function splitQuestion(text: string): { lead: string; detail: string } {
  const asked = /^([^?]*\?)\s+(\S[\s\S]*)$/.exec(text.trim())
  return asked ? { lead: asked[1], detail: asked[2] } : { lead: text.trim(), detail: '' }
}

/** What is read under it: what the agent says, and how it is answered when that is not in sight. */
export function under(q: AskedQuestion, g: Given): string {
  if (g.skipped) return 'Skipped: the agent decides this one.'
  return [splitQuestion(q.question).detail, q.multiple && 'Choose any that apply.'].filter(Boolean).join(' ')
}

/** While they are in view, their names are not said again. */
export const countWords = (asked: readonly AskedQuestion[]): string => `${asked.length} questions`

/** What was answered and not sent, by item: it is there when the person comes back to it, from another tab too. */
const unsent = new Map<string, Given[]>()

export const forget = (itemId: string): boolean => unsent.delete(itemId)

export function useGiven(itemId: string, asked: readonly AskedQuestion[] | null): [Given[], (next: Given[]) => void] {
  const [given, setGiven] = useState<Given[]>(() => unsent.get(itemId) ?? [])
  const set = (next: Given[]) => {
    unsent.set(itemId, next)
    setGiven(next)
  }
  return [(asked ?? []).map((_, i) => given[i] ?? NOTHING), set]
}
