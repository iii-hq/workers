/**
 * The words on the rows of the `state::*` calls the console has none for. It
 * words get, set, update, delete, list and list_groups itself, and these read
 * the same way.
 */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { unwrapEnvelope } from '@iii-dev/console-ui/format'
import { type ActionForms, actionTitle, callState } from '@iii-dev/console-ui/row-words'

type Fields = Record<string, unknown>

const fields = (value: unknown): Fields =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {}
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

const LIST: ActionForms = ['list', 'listing', 'listed']

const WORDED = new Set([
  'state::compare-and-set',
  'state::list_keys',
  'state::entries',
  'state::scopes',
  'state::watchers',
])
export const hasStateWords = (functionId: string) => WORDED.has(functionId)

export function stateRowSummary(message: FunctionCallMessage): FunctionCallRowSummary | null {
  const state = callState(message)
  const input = fields(message.input)
  const out = fields(state === 'done' ? unwrapEnvelope(message.output) : undefined)
  const say = (forms: ActionForms, thing: string) => ({ title: actionTitle(state, forms, thing) })
  const scope = text(input.scope)
  const key = text(input.key)

  if (message.functionId === 'state::scopes') return say(LIST, 'the groups in state')
  if (!scope) return null
  switch (message.functionId) {
    case 'state::compare-and-set': {
      if (!key) return null
      const name = `${scope} / ${key}`
      // A swap to `null` is how a worker deletes a key.
      const deletes = 'value' in input && input.value === null
      // Somebody else's value stays: the call answered, and saved nothing.
      if (out.swapped === false)
        return {
          title: `Did not ${deletes ? 'delete' : 'save'} ${name} in state`,
          subtitle: input.expected == null ? 'It already has a value' : 'Its value is not the expected one',
        }
      if (deletes) return say(['delete', 'deleting', 'deleted'], `${name} in state`)
      const words = say(['save', 'saving', 'saved'], `${name} in state`)
      return out.swapped === true
        ? { ...words, link: { text: name, to: { page: 'state-manager', context: { scope, key } } } }
        : words
    }
    case 'state::list_keys': {
      const count = Array.isArray(out.keys) ? out.keys.length : undefined
      const keys = count === undefined ? 'the keys' : count === 1 ? '1 key' : `${count} keys`
      return say(LIST, `${keys} of ${scope} in state`)
    }
    case 'state::entries':
      return say(['read', 'reading', 'read'], `${scope} in state`)
    case 'state::watchers':
      return say(['look up', 'looking up', 'looked up'], `who follows ${key ? `${scope} / ${key}` : scope} in state`)
    default:
      return null
  }
}
