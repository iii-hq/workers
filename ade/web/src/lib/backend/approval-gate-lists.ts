/**
 * The person's own lists on the `approval-gate` configuration entry: which
 * functions always ask them (`always_ask`), whose worker's mark is ignored
 * (`needs_no_human`), and which never run (`never`, read here, not written).
 */

import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'
import {
  type GateEntry,
  gateEntry,
  inEntryTurn,
  type SaveResult,
  updateApprovalGateEntry,
} from '@/lib/backend/approval-gate-config'
import { getIiiClient } from '@/lib/iii-client'
import {
  getConfiguration,
  getConfigurationSchema,
  type JsonSchema,
  type JsonValue,
} from '@/pages/Configuration/tabs/WorkersTab/api'

/** The lists a person changes in Settings. */
export type EditableGateList = 'always_ask' | 'needs_no_human'

/** Entries as stored: function ids, globs, `<namespace>/` qualified ones. */
export type GateLists = Record<EditableGateList | 'never', string[]>

export const GATE_LIST_LABEL: Record<EditableGateList, string> = {
  always_ask: 'Always ask me',
  needs_no_human: "Ignore a worker's mark",
}

export interface GateListsView {
  lists: GateLists
  /** The editable lists this gate has. An older gate refuses an entry with a
   *  field it doesn't know. */
  known: Record<EditableGateList, boolean>
}

/** One entry put on a list or taken off it. */
export interface GateListChange {
  list: EditableGateList
  entry: string
  listed: boolean
}

export function gateList(
  entry: GateEntry,
  list: keyof GateLists | 'always_judge',
): string[] {
  const value: JsonValue | undefined = entry[list]
  if (value === undefined || value === null) return []
  if (
    !Array.isArray(value) ||
    !value.every((item): item is string => typeof item === 'string')
  ) {
    throw new Error(`\`${list}\` is not a list of functions`)
  }
  return value
}

function listsOf(entry: GateEntry): GateLists {
  return {
    never: gateList(entry, 'never'),
    always_ask: gateList(entry, 'always_ask'),
    needs_no_human: gateList(entry, 'needs_no_human'),
  }
}

/** The lists with `changes` made, in order; every other entry stays. */
export function withGateListChanges(
  lists: GateLists,
  changes: readonly GateListChange[],
): GateLists {
  const next = { ...lists }
  for (const { list, entry, listed } of changes) {
    if (!listed) next[list] = next[list].filter((item) => item !== entry)
    else if (!next[list].includes(entry)) next[list] = [...next[list], entry]
  }
  return next
}

/** `laptop/shell::*` is `['laptop', 'shell::*']`. An id may hold a `/` itself
 *  (`openai-codex::codex/gpt`): only what has no `:` is a namespace. */
export function splitNamespace(pattern: string): [string | null, string] {
  const slash = pattern.indexOf('/')
  const namespace = pattern.slice(0, Math.max(slash, 0))
  if (!namespace || namespace.includes(':')) return [null, pattern]
  return [namespace, pattern.slice(slash + 1)]
}

/** What this gate can be told, from the schema it registered for its entry:
 *  the configuration worker checks every write against that same schema. */
function knownLists(schema: JsonSchema | null): GateListsView['known'] {
  const properties = schema?.properties
  if (!properties || typeof properties !== 'object') {
    throw new Error('The approval gate has not described its settings yet')
  }
  return {
    always_ask: 'always_ask' in properties,
    needs_no_human: 'needs_no_human' in properties,
  }
}

/** The entry as stored, after the saves this page still has under way, and
 *  which of the lists this gate has. */
export function loadGateEntry(): Promise<{
  entry: GateEntry
  known: GateListsView['known']
}> {
  return inEntryTurn(async () => {
    const client = await getIiiClient()
    const id = await resolveConfigurationId(client, 'approval-gate')
    const [value, { schema }] = await Promise.all([
      getConfiguration(id),
      getConfigurationSchema(id),
    ])
    return { entry: gateEntry(value), known: knownLists(schema) }
  })
}

export async function loadGateLists(): Promise<GateListsView> {
  const { entry, known } = await loadGateEntry()
  return { lists: listsOf(entry), known }
}

/** The entry with this list. An empty one leaves it, as the gate itself
 *  writes it, so an entry without lists also suits a gate that doesn't know
 *  them. */
export function withGateList(
  entry: GateEntry,
  list: EditableGateList,
  items: string[],
): GateEntry {
  const next = { ...entry }
  if (items.length > 0) next[list] = items
  else delete next[list]
  return next
}

/** Make `changes` on the entry as it is stored now. `missing` are those that
 *  aren't in the lists afterwards, or aren't known to be. */
export async function saveGateListChanges(
  changes: readonly GateListChange[],
): Promise<
  Pick<SaveResult, 'notSaved' | 'known' | 'notice'> & {
    lists: GateLists | null
    missing: readonly GateListChange[]
  }
> {
  // Of two clicks on one entry, the last one is what is wanted.
  const wanted = changes.filter(
    ({ list, entry }, index) =>
      !changes
        .slice(index + 1)
        .some((later) => later.list === list && later.entry === entry),
  )
  const isMade = (lists: GateLists, { list, entry, listed }: GateListChange) =>
    lists[list].includes(entry) === listed
  const { stored, notSaved, known, notice } = await updateApprovalGateEntry(
    (entry) => {
      const lists = withGateListChanges(listsOf(entry), changes)
      return changes.reduce(
        (next, { list }) => withGateList(next, list, lists[list]),
        entry,
      )
    },
    {
      holds: (entry) => {
        const lists = listsOf(entry)
        return wanted.every((change) => isMade(lists, change))
      },
    },
  )
  const result = { notSaved, known, notice }
  try {
    const lists = stored && listsOf(stored)
    const missing = notSaved
      ? wanted.filter((change) => !lists || !isMade(lists, change))
      : []
    return { ...result, lists, missing }
  } catch {
    return { ...result, lists: null, missing: wanted }
  }
}
