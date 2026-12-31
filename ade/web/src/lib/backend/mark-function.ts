/**
 * A person's lasting answer about one function, given from a call that waits:
 * "always ask me" or "doesn't need me". It changes the approval gate's entry
 * and answers no call.
 */

import {
  type GateEntry,
  type SaveResult,
  updateApprovalGateEntry,
} from '@/lib/backend/approval-gate-config'
import {
  gateList,
  loadGateEntry,
  withGateList,
} from '@/lib/backend/approval-gate-lists'
import {
  exactEntry,
  readableRules,
  stops,
} from '@/lib/backend/approval-gate-patterns'
import type { FunctionEntry } from '@/lib/functions'
import { fetchFunctionsCatalog } from '@/lib/functions-catalog'
import { runsAnything } from '@/lib/permissions/runs-anything'
import type { JsonValue } from '@/pages/Configuration/tabs/WorkersTab/api'
import { jsonEqual } from '@/pages/Configuration/tabs/WorkersTab/dirty'

/** The call the person looks at. */
export interface MarkedCall {
  functionId: string
  namespace?: string
  /** No "always" counts for this call. */
  eachTime?: boolean
  /** The caller knows that no lasting answer is possible here. */
  noLastingAnswer?: boolean
}

export type LastingAnswer = 'always_ask' | 'runs_unasked'

/** What an answer changes beyond itself. The person reads it, and only this
 *  is then written. */
export type MarkEffect = {
  /** What comes off `always_ask`. */
  asksOff: string[]
  /** The functions whose earlier "doesn't need me" goes. */
  answersOff: string[]
  /** The gate denies agents every configuration write while one of its lists
   *  has an entry: whether that starts. */
  configurationDenied: boolean
}

/** For each answer what it changes, or in words why it isn't offered. */
export type MarkOffer = Record<LastingAnswer, MarkEffect | string>

/** The fields an answer changes, as they were and as it left them. */
export interface MarkChange {
  before: GateEntry
  after: GateEntry
}

/** How an answer was saved; `change` is what an undo takes back. */
export type MarkResult = Pick<SaveResult, 'notSaved' | 'known' | 'notice'> & {
  /** Not saved, because it would no longer do what the person read. */
  changed: boolean
  change: MarkChange | null
  /** It is stored since this answer, and wasn't before. */
  made: boolean
  /** Not undone: it would take the last entry off the lists, and agents could
   *  then write configuration. It goes on once the person says yes to that. */
  opens?: true
}

const CHANGED = 'This changed meanwhile.'
const IN_SETTINGS = 'That is in Settings, General, Permissions.'

/** On the allow lines written here, so that they are told from a person's own. */
const RULE_ID_PREFIX = 'needs-no-person:'

interface Facts {
  known: { always_ask: boolean }
  /** The function as registered now in the call's own namespace. */
  registered: FunctionEntry | undefined
}

function ruleField(rule: JsonValue, field: string): string {
  if (!rule || typeof rule !== 'object' || Array.isArray(rule)) return ''
  const value = rule[field]
  return typeof value === 'string' ? value : ''
}

const writtenHere = (rule: JsonValue) =>
  ruleField(rule, 'rule_id') === RULE_ID_PREFIX + ruleField(rule, 'function')

/** Whether `entry` names exactly this function, in whatever namespace. */
const names = (entry: string, functionId: string) =>
  entry === functionId ||
  (entry.endsWith(`/${functionId}`) &&
    exactEntry(functionId, entry.slice(0, -functionId.length - 1)) === entry)

function whyNoAlwaysAsk(call: MarkedCall, { known }: Facts): string | null {
  if (!known.always_ask) return 'This approval gate has no list for it.'
  if (!exactEntry(call.functionId))
    return "The approval gate can't name this function in a list."
  return null
}

function whyStillNeeded(
  call: MarkedCall,
  entry: GateEntry,
  { registered }: Facts,
): string | null {
  const { functionId, namespace } = call
  if (call.eachTime || registered?.needsHuman === 'each_time')
    return 'A person decides on this one every time.'
  if (call.noLastingAnswer) return 'This call needs your answer each time.'
  if (runsAnything(functionId))
    return 'What it does depends on what it is given, so each call is yours to decide.'
  if (!namespace)
    return 'The call names no namespace, so it would count in every one.'
  const target = exactEntry(functionId, namespace)
  if (!target || !exactEntry(functionId))
    return "The approval gate can't name this function alone in a rule."
  if (!registered)
    return "It isn't in the list of connected functions, so what its worker says about it isn't known."
  if (entry.policy !== undefined && entry.policy !== null)
    return 'A policy function decides here, and a rule would come before it.'
  if (!readableRules(entry.rules))
    return "The approval gate can't read its stored rules. Fix them first."
  const never = gateList(entry, 'never').find((item) => stops(item, call))
  if (never) return `"${never}" on your "never" list covers it.`
  const ask = gateList(entry, 'always_ask').find(
    (item) => item !== target && stops(item, call),
  )
  if (ask) return `"${ask}" on your "always ask" list covers it. ${IN_SETTINGS}`
  // What a function can do doesn't show in its name or its inputs. The one who
  // wrote it says so.
  if (registered.needsHuman)
    return `Its worker says that a person must allow each call. ${IN_SETTINGS}`
  if (!registered.needsNobody)
    return "Its worker doesn't say that it can run without a person."
  // If its worker wants a person later, the gate asks again: not when the
  // mark is set aside already.
  const aside = gateList(entry, 'needs_no_human').find((item) =>
    stops(item, call),
  )
  if (aside)
    return `"${aside}" under "Ignore a worker's mark" covers it, so its worker could no longer ask for you. ${IN_SETTINGS}`
  if (hasFloor(entry) && !hasFloor(askNoMore(entry, call)))
    return "It's the last entry on your lists. Taking it off would let agents change settings. Do that in Settings, if you want it."
  return null
}

async function readFacts(
  { functionId, namespace }: MarkedCall,
  { fresh = false } = {},
) {
  const [{ entry, known }, catalog] = await Promise.all([
    loadGateEntry(),
    fetchFunctionsCatalog({ fresh }),
  ])
  // The same id elsewhere is another worker's function: it has no say here.
  const registered = catalog.find(
    (item) => item.id === functionId && item.namespace === namespace,
  )
  return { entry, facts: { known, registered } satisfies Facts }
}

const FLOOR = [
  'never',
  'always_ask',
  'always_judge',
  'needs_no_human',
] as const

/** While it has one, the gate denies agents every configuration write. */
const hasFloor = (entry: GateEntry) =>
  FLOOR.some((list) => gateList(entry, list).length > 0)

function effectOf(before: GateEntry, after: GateEntry): MarkEffect {
  const asks = gateList(after, 'always_ask')
  const answers = (entry: GateEntry) =>
    (Array.isArray(entry.rules) ? entry.rules : [])
      .filter(writtenHere)
      .map((rule) => ruleField(rule, 'function'))
  return {
    asksOff: gateList(before, 'always_ask').filter(
      (item) => !asks.includes(item),
    ),
    answersOff: answers(before).filter(
      (target) => !answers(after).includes(target),
    ),
    configurationDenied: !hasFloor(before) && hasFloor(after),
  }
}

/** What an answer does to an entry, and why it isn't offered on one. */
function answering(call: MarkedCall, answer: LastingAnswer, facts: Facts) {
  return answer === 'always_ask'
    ? {
        make: (entry: GateEntry) => askAlways(entry, call.functionId),
        why: () => whyNoAlwaysAsk(call, facts),
      }
    : {
        make: (entry: GateEntry) => askNoMore(entry, call),
        why: (entry: GateEntry) => whyStillNeeded(call, entry, facts),
      }
}

export async function loadMarkOffer(call: MarkedCall): Promise<MarkOffer> {
  const { entry, facts } = await readFacts(call)
  const offer = (answer: LastingAnswer) => {
    const { make, why } = answering(call, answer, facts)
    return why(entry) ?? effectOf(entry, make(entry))
  }
  return {
    always_ask: offer('always_ask'),
    runs_unasked: offer('runs_unasked'),
  }
}

function askAlways(entry: GateEntry, functionId: string): GateEntry {
  const asks = gateList(entry, 'always_ask')
  const rules = Array.isArray(entry.rules) ? entry.rules : []
  const gone = rules
    .filter(writtenHere)
    .map((rule) => ruleField(rule, 'function'))
    .filter((target) => names(target, functionId))
  let next = entry
  if (gone.length > 0) {
    next = {
      ...next,
      rules: rules.filter(
        (rule) =>
          !writtenHere(rule) || !gone.includes(ruleField(rule, 'function')),
      ),
    }
  }
  if (asks.includes(functionId)) return next
  return withGateList(next, 'always_ask', [...asks, functionId])
}

function askNoMore(
  entry: GateEntry,
  { functionId, namespace }: MarkedCall,
): GateEntry {
  const target = exactEntry(functionId, namespace)
  const rules = readableRules(entry.rules)
  if (!target || !rules) throw new Error('The approval gate settings changed')
  const rule: JsonValue = {
    function: target,
    action: 'allow',
    rule_id: RULE_ID_PREFIX + target,
  }
  let next = entry
  // At the end: every line the person wrote is read before it.
  if (!rules.some((item) => jsonEqual(item, rule)))
    next = { ...next, rules: [...rules, rule] }
  const asks = gateList(entry, 'always_ask')
  if (!asks.includes(target)) return next
  return withGateList(
    next,
    'always_ask',
    asks.filter((item) => item !== target),
  )
}

/** Write the answer into the entry as stored now, if it still does there what
 *  the person `confirmed`, and nothing else. */
export async function markFunction(
  call: MarkedCall,
  answer: LastingAnswer,
  confirmed: MarkEffect,
): Promise<MarkResult> {
  const { facts } = await readFacts(call, { fresh: true })
  const { make, why } = answering(call, answer, facts)
  let changed = false
  const refuse = (entry: GateEntry) => {
    changed = false
    const reason = why(entry)
    if (reason) return `${CHANGED} ${reason}`
    const next = make(entry)
    changed =
      !jsonEqual(next, entry) && !jsonEqual(effectOf(entry, next), confirmed)
    return changed ? CHANGED : null
  }
  const { stored, notSaved, known, notice, base } =
    await updateApprovalGateEntry(make, { refuse })
  const change = !notSaved && base ? difference(base, make(base)) : null
  return {
    notSaved,
    known,
    notice,
    changed: changed && notSaved === CHANGED,
    made: change !== null,
    // An undo that could only refuse is none.
    change: change && stored && holds(stored, change.after) ? change : null,
  }
}

const holds = (entry: GateEntry, fields: GateEntry) =>
  Object.keys(fields).every((field) => jsonEqual(entry[field], fields[field]))

const FIELDS = ['rules', 'always_ask'] as const

function difference(from: GateEntry, to: GateEntry): MarkChange | null {
  const change: MarkChange = { before: {}, after: {} }
  for (const field of FIELDS) {
    if (jsonEqual(from[field], to[field])) continue
    change.before[field] = from[field] ?? null
    change.after[field] = to[field] ?? null
  }
  return Object.keys(change.before).length > 0 ? change : null
}

/** Put back exactly what an answer changed, a rule at its old place too. If
 *  one of those fields was changed since, nothing is. `mayOpen`: the person
 *  knows that agents can write configuration afterwards; without it an undo
 *  that empties the lists, as they are stored now, is not made. */
export async function undoMark(
  { before, after }: MarkChange,
  mayOpen = false,
): Promise<MarkResult> {
  const undone = (entry: GateEntry): GateEntry => {
    if (holds(entry, before)) return entry
    const next = { ...entry }
    for (const field of Object.keys(before)) {
      if (before[field] === null) delete next[field]
      else next[field] = before[field]
    }
    return next
  }
  let opens = false
  const { notSaved, known, notice } = await updateApprovalGateEntry(
    undone,
    {
      refuse: (entry) => {
        opens = false
        if (!holds(entry, after) && !holds(entry, before))
          return "These settings were changed since, so nothing is put back. Look under rules and always_ask in the approval gate's configuration."
        opens = !mayOpen && hasFloor(entry) && !hasFloor(undone(entry))
        return opens ? "It's the last entry on your lists." : null
      },
    },
  )
  return {
    notSaved,
    known,
    notice,
    changed: false,
    made: !notSaved,
    ...(opens && notSaved ? { opens } : {}),
    change: null,
  }
}
