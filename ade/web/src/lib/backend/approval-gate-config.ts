/**
 * Read/write deployment permission defaults from the canonical
 * `approval-gate` configuration entry (single source — no localStorage).
 */

import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { HarnessFunctionPolicy } from '@/lib/backend/harness-send'
import { functionRegistered } from '@/lib/function-presence'
import { getIiiClient } from '@/lib/iii-client'
import {
  getConfiguration,
  type JsonValue,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'
import { jsonEqual } from '@/pages/Configuration/tabs/WorkersTab/dirty'

export interface ApprovalGateConfigView {
  default_mode: PermissionMode
  rules: JsonValue[]
}

interface StructuredRule {
  function?: string
  action?: string
  modes?: string[]
  args?: JsonValue
}

/** Accept only the three supported policy modes before applying stored deployment defaults. */
function isPermissionMode(v: unknown): v is PermissionMode {
  return v === 'manual' || v === 'auto' || v === 'full'
}

/** Normalize missing or malformed rule collections without treating an object as a rule list. */
function asRulesArray(value: JsonValue | undefined): JsonValue[] {
  return Array.isArray(value) ? value : []
}

const RULE_KEYS = ['function', 'action', 'rule_id', 'modes', 'args']

/** Whether a rule allows a function whatever its arguments, as an allowlist
 *  entry does. The gate reads `args` null or empty as no limit; one with a key
 *  or `args` the gate cannot read may be a limit, so it does not count. */
function takesAnyArgs(rule: StructuredRule): boolean {
  return (
    Object.keys(rule).every((key) => RULE_KEYS.includes(key)) &&
    JSON.stringify(rule.args ?? {}) === '{}'
  )
}

/** Extract auto-mode trust globs from mode-scoped allow rules. One with
 *  argument limits is not trust in the whole function and is left out. */
export function autoAllowSeedFromRules(rules: JsonValue[]): string[] {
  const out: string[] = []
  for (const entry of rules) {
    if (typeof entry === 'string') continue
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue
    const rule = entry as StructuredRule
    if (rule.action !== 'allow') continue
    if (!rule.modes?.includes('auto') || !takesAnyArgs(rule)) continue
    if (typeof rule.function === 'string' && rule.function.length > 0) {
      out.push(rule.function)
    }
  }
  return out.sort()
}

/** Derive the harness structural floor from deployment rules. */
export function deriveFunctionPolicy(
  rules: JsonValue[],
): HarnessFunctionPolicy {
  // Keep in lockstep with `FALLBACK_FUNCTION_POLICY` (real.ts): the
  // structural floor must not shrink the moment an approval-gate entry
  // exists. `shell::workspace::*` is the console's own control plane.
  const deny = new Set<string>([
    'approval::*',
    'configuration::register',
    // Atomic register/seed twin — same schema/seed power under a new name.
    'configuration::ensure',
    'shell::workspace::*',
  ])
  for (const entry of rules) {
    if (typeof entry === 'string') {
      if (entry.startsWith('!')) deny.add(entry.slice(1))
      continue
    }
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue
    const rule = entry as StructuredRule
    if (rule.action === 'deny' && typeof rule.function === 'string') {
      deny.add(rule.function)
    }
  }
  return {
    allow: ['*'],
    deny: Array.from(deny).sort(),
    expose: 'agent_call',
  }
}

/** Load policy defaults from the addressed approval-gate instance, never a global legacy ID.
 *  Without an approval-gate worker (a new user's stack has none) this is the
 *  empty configuration, read without calling it: every send loads these
 *  defaults, and calling a function nobody registered logs an engine error
 *  each time (Sentinel then lists them as issues). No rules derive the same
 *  structural floor as `FALLBACK_FUNCTION_POLICY`. */
export async function loadApprovalGateConfig(): Promise<ApprovalGateConfigView> {
  if (!(await functionRegistered('approval-gate::configuration-id'))) {
    return { default_mode: 'manual', rules: [] }
  }
  const id = await resolveConfigurationId(await getIiiClient(), 'approval-gate')
  const raw = await getConfiguration(id)
  const obj =
    raw && typeof raw === 'object' && !Array.isArray(raw)
      ? (raw as Record<string, JsonValue>)
      : {}
  return configView(obj)
}

function configView(entry: GateEntry): ApprovalGateConfigView {
  return {
    default_mode: isPermissionMode(entry.default_mode)
      ? entry.default_mode
      : 'manual',
    rules: asRulesArray(entry.rules),
  }
}

/** Replace only auto-exclusive allow rules, preserving manual, shared-mode and deny policies
 *  and, as written, rules with argument limits. */
function withoutAutoSeedRules(rules: JsonValue[]): JsonValue[] {
  return rules.filter((entry) => {
    if (typeof entry === 'string') return true
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) return true
    const rule = entry as StructuredRule
    if (rule.action !== 'allow' || !takesAnyArgs(rule)) return true
    return !(rule.modes?.length === 1 && rule.modes[0] === 'auto')
  })
}

/** The gate's stored entry, with every field it holds. */
export type GateEntry = Record<string, JsonValue>

export function gateEntry(value: JsonValue): GateEntry {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw new Error('Approval gate configuration is not an object')
  }
  return value
}

const CROSSED =
  'Somebody else changed these settings at the same moment. Check the lists.'
const MAY_BE_MISSING = ' A change may be missing.'
const ANSWER_LOST =
  'The answer to a save got lost. A change made at the same moment may be missing. Check the lists.'

/** Answers after which nothing was written: the configuration worker's
 *  refusals, a call that reached nobody, one too large to be sent. */
const REFUSALS = [
  'SCHEMA_INVALID',
  'SCHEMA_UNAVAILABLE',
  'NOT_REGISTERED',
  'INVALID_ID',
  'function_not_found',
  'payload_too_large',
]

/** An error's fields. The engine's own are plain objects, not an `Error`. */
function errorFields(error: unknown): { code: string; message: string } {
  const { code, message } = Object(error) as Record<string, unknown>
  return {
    code: typeof code === 'string' ? code : '',
    message: typeof message === 'string' ? message : '',
  }
}

/** Why something failed, in words, and never nothing. */
export function reasonOf(error: unknown): string {
  if (typeof error === 'string' && error.trim()) return error
  const { code, message } = errorFields(error)
  return [code, message].filter(Boolean).join(': ') || 'No reason was given'
}

/** How a save went, by what the entry holds afterwards. */
export interface SaveResult {
  /** The entry as stored now; null when it can't be read. */
  stored: GateEntry | null
  /** Why what was wanted isn't in it. */
  notSaved: string | null
  /** False when `notSaved` is only a fear: nobody could look, or the write may
   *  arrive yet. */
  known: boolean
  /** What the person has to know, also of a save that worked. */
  notice: string | null
  /** The entry the change was last made on. */
  base: GateEntry | null
}

export interface SaveOptions {
  /** Why the change must not be made on an entry; one that crossed is then
   *  stored again without it. */
  refuse?: (entry: GateEntry) => string | null
  /** Whether an entry has what was wanted. By default, when the change makes
   *  no difference to it. */
  holds?: (entry: GateEntry) => boolean
}

let lastTurn: Promise<unknown> = Promise.resolve()

/** Reads and writes of the gate's entry from this page take turns, so that a
 *  read never answers with what was there before a write. */
export function inEntryTurn<T>(work: () => Promise<T>): Promise<T> {
  const turn = lastTurn.then(work)
  lastTurn = turn.catch(() => undefined)
  return turn
}

/**
 * Change the gate's entry: read it, apply `change`, write the whole value.
 * The configuration worker takes no "only if unchanged", so two writers can
 * cross, which shows in the value ours replaced. Ours is then made once more
 * on that one, and the person is told, whatever comes of it.
 */
export function updateApprovalGateEntry(
  change: (entry: GateEntry) => GateEntry,
  options: SaveOptions = {},
): Promise<SaveResult> {
  return inEntryTurn(() =>
    save(change, options).catch((error: unknown) => ({
      // Not even read, so nothing was written.
      stored: null,
      notSaved: reasonOf(error),
      known: true,
      notice: null,
      base: null,
    })),
  )
}

async function save(
  change: (entry: GateEntry) => GateEntry,
  {
    refuse = () => null,
    holds = (entry) => jsonEqual(change(entry), entry),
  }: SaveOptions,
): Promise<SaveResult> {
  const id = await resolveConfigurationId(await getIiiClient(), 'approval-gate')
  const read = async () => gateEntry(await getConfiguration(id))
  /** Whether it replaced something else than `expected`. */
  const write = async (value: GateEntry, expected: GateEntry) => {
    const { old_value } = await setConfiguration({ id, value })
    return old_value && !jsonEqual(old_value, expected)
      ? gateEntry(old_value)
      : null
  }
  let base: GateEntry | null = null
  let reason: string | null = null
  let notice: string | null = null
  /** The entry with ours, or as it is where ours doesn't fit. */
  const make = (entry: GateEntry) => {
    try {
      reason = refuse(entry)
      if (reason) return entry
      const next = change(entry)
      base = entry
      return next
    } catch (error) {
      reason = reasonOf(error)
      return entry
    }
  }

  const before = await read()
  const ours = make(before)
  if (jsonEqual(ours, before))
    return { stored: before, notSaved: reason, known: true, notice, base }
  /** A write may have got through without our hearing of it. */
  let unheard = false
  try {
    const theirs = await write(ours, before)
    if (!theirs)
      return { stored: ours, notSaved: null, known: true, notice, base }
    notice = CROSSED + MAY_BE_MISSING
    if (!(await write(make(theirs), ours))) notice = CROSSED
  } catch (error) {
    reason = reasonOf(error)
    unheard = !REFUSALS.includes(errorFields(error).code)
  }
  // It failed or crossed: only the entry itself says what became of it.
  try {
    const stored = await read()
    // As it was before, a write that failed replaced nothing.
    if (unheard && !jsonEqual(stored, before)) notice ??= ANSWER_LOST
    const notSaved = has(stored, holds) ? null : (reason ?? CROSSED)
    // Without an answer, it may still arrive after this look.
    const known = !unheard || notSaved === null
    return { stored, notSaved, known, notice, base }
  } catch (error) {
    const known = !unheard && !notice
    if (unheard) notice ??= ANSWER_LOST
    const notSaved = reason ?? reasonOf(error)
    return { stored: null, notSaved, known, notice, base }
  }
}

function has(entry: GateEntry, holds: (entry: GateEntry) => boolean): boolean {
  try {
    return holds(entry)
  } catch {
    return false
  }
}

/** Persist default mode + auto allowlist into the deployment rules list. */
export async function saveApprovalGateDefaults(
  defaultMode: PermissionMode,
  allowlist: string[],
): Promise<SaveResult & { view: ApprovalGateConfigView | null }> {
  const seedRules: JsonValue[] = allowlist.map((function_id) => ({
    function: function_id,
    action: 'allow',
    modes: ['auto'],
  }))
  const result = await updateApprovalGateEntry(
    (entry) => ({
      ...entry,
      default_mode: defaultMode,
      rules: [...withoutAutoSeedRules(asRulesArray(entry.rules)), ...seedRules],
    }),
    {
      holds: (entry) => {
        const { default_mode, rules } = configView(entry)
        const allowed = new Set(autoAllowSeedFromRules(rules))
        return (
          default_mode === defaultMode &&
          allowed.size === new Set(allowlist).size &&
          allowlist.every((function_id) => allowed.has(function_id))
        )
      },
    },
  )
  return { ...result, view: result.stored && configView(result.stored) }
}

/** The stored mode and allowlist for Settings, after the saves this page still
 *  has under way. It fails where they aren't known, and assumes nothing. */
export function loadStoredDefaults(): Promise<{
  defaultMode: PermissionMode
  allowlist: string[]
}> {
  return inEntryTurn(async () => {
    const client = await getIiiClient()
    const id = await resolveConfigurationId(client, 'approval-gate')
    const entry = gateEntry(await getConfiguration(id))
    // The gate itself takes a missing mode for manual.
    const mode = entry.default_mode ?? 'manual'
    if (!isPermissionMode(mode))
      throw new Error(`The stored mode is none of its modes: ${String(mode)}`)
    return {
      defaultMode: mode,
      allowlist: autoAllowSeedFromRules(asRulesArray(entry.rules)),
    }
  })
}

/** Derive UI defaults and the function-policy floor from the addressed gate's stored rules. */
export async function loadApprovalGateDefaults(): Promise<{
  defaultMode: PermissionMode
  allowlist: string[]
  functionPolicy: HarnessFunctionPolicy
}> {
  const cfg = await loadApprovalGateConfig()
  return {
    defaultMode: cfg.default_mode,
    allowlist: autoAllowSeedFromRules(cfg.rules),
    functionPolicy: deriveFunctionPolicy(cfg.rules),
  }
}
