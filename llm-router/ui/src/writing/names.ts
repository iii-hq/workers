/** Names for what the page lists, in the person's words. */
import type { JsonValue, ModelOption } from '@iii-dev/console-ui'
import type { Kind, Live } from './live'
import { CHAT, TITLE } from './rules'
import { asObject, at } from './value'

/** The first choice of the model picker. */
export function automaticLabel(live: Live): string {
  const { automaticModel, models } = live
  if (automaticModel) return `Automatic · ${models.list.find((m) => m.id === automaticModel)?.label ?? automaticModel}`
  const unknown = live.loading || live.kinds.error || models.error
  return unknown ? 'Automatic' : 'Automatic · no model yet'
}

/** An entry of the order: `gpt-6-luna`, `openai::gpt-6-luna`, `openai::default` or `default`. */
export function orderLabel(entry: string, models: readonly ModelOption[]): string {
  if (entry === 'default') return 'The usual model of every provider'
  const cut = entry.indexOf('::')
  if (cut < 0) return `${entry}, from any provider`
  const provider = entry.slice(0, cut)
  const model = entry.slice(cut + 2)
  if (model === 'default') return `The usual model of ${provider}`
  return `${models.find((option) => option.id === entry)?.label ?? model}, from ${provider}`
}

/** Both kinds of title are the router's own, so the page says what sets them apart. */
const TITLES: Record<string, { label: string; note: string }> = {
  [TITLE]: { label: 'All titles', note: 'Chat titles follow these settings too, where theirs are empty.' },
  [CHAT]: { label: 'Chat titles', note: 'What your chats are called.' },
}

export const kindLabel = (kind: Kind) => TITLES[kind.id]?.label ?? kind.label

/** What a kind's texts are for, or why there are none now. */
export function kindNote(kind: Kind): string {
  if (kind.running) {
    const everyday = kind.worker === 'llm-router' ? 'For every worker that sends or saves one.' : undefined
    return TITLES[kind.id]?.note ?? everyday ?? `Used by the ${kind.worker} worker.`
  }
  const why = kind.refused ? `Its worker describes it wrongly: ${kind.refused}.` : 'Its worker is stopped.'
  return `${why} Your settings are kept.`
}

const FIRST = [TITLE, CHAT]

/** The router's list and every kind that only has settings, the built-in ones first. */
export function allKinds(listed: readonly Kind[], root: JsonValue): Kind[] {
  const scopes = Object.values(asObject(at(root, ['scopes'])))
  const saved = [root, ...scopes].flatMap((where) => Object.keys(asObject(at(where, ['kinds']))))
  const missing = [...new Set(saved)].filter((id) => !listed.some((kind) => kind.id === id))
  const rank = ({ id }: Kind) => (FIRST.includes(id) ? FIRST.indexOf(id) : FIRST.length)
  return [...listed, ...missing.map((id) => ({ id, label: id, worker: null, running: false, defaults: null }))].sort(
    (a, b) => rank(a) - rank(b) || a.label.localeCompare(b.label),
  )
}
