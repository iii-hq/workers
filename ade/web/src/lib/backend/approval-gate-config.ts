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

export interface ApprovalGateConfigView {
  /** False: none was asked, and the rest is what holds without one. */
  has_gate: boolean
  default_mode: PermissionMode
  rules: JsonValue[]
}

interface StructuredRule {
  function?: string
  action?: string
  modes?: string[]
}

/** Accept only the three supported policy modes before applying stored deployment defaults. */
function isPermissionMode(v: unknown): v is PermissionMode {
  return v === 'manual' || v === 'auto' || v === 'full'
}

/** Normalize missing or malformed rule collections without treating an object as a rule list. */
function asRulesArray(value: JsonValue | undefined): JsonValue[] {
  return Array.isArray(value) ? value : []
}

/** Extract auto-mode trust globs from mode-scoped allow rules. */
export function autoAllowSeedFromRules(rules: JsonValue[]): string[] {
  const out: string[] = []
  for (const entry of rules) {
    if (typeof entry === 'string') continue
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue
    const rule = entry as StructuredRule
    if (rule.action !== 'allow') continue
    if (!rule.modes?.includes('auto')) continue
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
    return { has_gate: false, default_mode: 'manual', rules: [] }
  }
  const id = await resolveConfigurationId(await getIiiClient(), 'approval-gate')
  const raw = await getConfiguration(id)
  const obj =
    raw && typeof raw === 'object' && !Array.isArray(raw)
      ? (raw as Record<string, JsonValue>)
      : {}
  const default_mode = isPermissionMode(obj.default_mode)
    ? obj.default_mode
    : 'manual'
  return {
    has_gate: true,
    default_mode,
    rules: asRulesArray(obj.rules),
  }
}

/** Replace only auto-exclusive allow rules, preserving manual, shared-mode and deny policies. */
function withoutAutoSeedRules(rules: JsonValue[]): JsonValue[] {
  return rules.filter((entry) => {
    if (typeof entry === 'string') return true
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) return true
    const rule = entry as StructuredRule
    if (rule.action !== 'allow') return true
    return !(rule.modes?.length === 1 && rule.modes[0] === 'auto')
  })
}

/** Persist default mode + auto allowlist into the deployment rules list. */
export async function saveApprovalGateDefaults(
  defaultMode: PermissionMode,
  allowlist: string[],
): Promise<ApprovalGateConfigView> {
  const id = await resolveConfigurationId(await getIiiClient(), 'approval-gate')
  const raw = await getConfiguration(id)
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error('Approval gate configuration is not an object')
  }
  const baseRules = withoutAutoSeedRules(asRulesArray(raw.rules))
  const seedRules: JsonValue[] = allowlist.map((function_id) => ({
    function: function_id,
    action: 'allow',
    modes: ['auto'],
  }))
  const nextRules = [...baseRules, ...seedRules]
  const payload = {
    ...raw,
    default_mode: defaultMode,
    rules: nextRules,
  }
  await setConfiguration({ id, value: payload })
  return {
    has_gate: true,
    default_mode: defaultMode,
    rules: nextRules,
  }
}

/** Derive UI defaults and the function-policy floor from the addressed gate's stored rules. */
export async function loadApprovalGateDefaults(): Promise<{
  hasGate: boolean
  defaultMode: PermissionMode
  allowlist: string[]
  functionPolicy: HarnessFunctionPolicy
}> {
  const cfg = await loadApprovalGateConfig()
  return {
    hasGate: cfg.has_gate,
    defaultMode: cfg.default_mode,
    allowlist: autoAllowSeedFromRules(cfg.rules),
    functionPolicy: deriveFunctionPolicy(cfg.rules),
  }
}
