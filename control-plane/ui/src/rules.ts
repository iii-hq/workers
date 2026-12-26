/**
 * What a rule of this machine can do, and what each choice means (D-333). The control plane refuses, or runs
 * nothing for, a choice that is not offered here (`policies.rs`).
 */

import { kindWord } from './model'
import type { Policy } from './types'

/** The field of the most this machine spends in a day (D-334), in the form and in the address that opens it. */
export const DAILY = ['budgets', 'machine', 'daily_cost_usd']

export const dailyHref = (configurationId: string) =>
  `#/configuration/workers/${[configurationId, ...DAILY].map(encodeURIComponent).join('/')}`

/** What the workers here let be done to each kind of work; null until they were read. */
export type Can = ReadonlyMap<string, ReadonlySet<string>> | null

export function canOf(
  providers: readonly { kinds: readonly { kind?: string; capabilities?: readonly string[] }[] }[],
): NonNullable<Can> {
  const can = new Map<string, Set<string>>()
  for (const { kind, capabilities } of providers.flatMap((p) => p.kinds)) {
    if (!kind) continue
    const own = can.get(kind) ?? new Set<string>()
    for (const c of capabilities ?? []) own.add(c)
    can.set(kind, own)
  }
  return can
}

/** Telling and asking always run. Pausing and stopping need a worker that lets it, and work that still runs. */
export function runs(rule: Policy, action: string, can: Can): boolean {
  if (action !== 'pause' && action !== 'stop') return true
  if (rule.when === 'pressure') return action === 'pause'
  if (rule.when === 'failed' || rule.when === 'diverged') return false
  return rule.kinds.some((kind) => can?.get(kind)?.has(action))
}

/** What it goes on doing meanwhile. */
const GOES_ON: Record<string, string> = {
  budget_exceeded: 'it goes on spending',
  idle_timeout: 'it stays open',
  max_duration: 'it goes on running',
  pressure: 'everything goes on running',
}

/** What the choice of a rule does, in one line. */
export function effectOf(rule: Policy, can: Can): string {
  const goesOn = GOES_ON[rule.when] ?? 'nothing else changes'
  if (rule.do === 'notify') return `You get a notice, and ${goesOn}.`
  if (rule.do === 'ask') return `You're asked what to do, and ${goesOn} until you answer.`
  // Not said before the workers answered: it may well run.
  if (can && !runs(rule, rule.do, can))
    return `It can't run: iii can't ${rule.do} ${rule.kinds.map((k) => `${kindWord(k).toLowerCase()}s`).join(' or ')} here, so nothing happens. Choose another.`
  if (rule.when === 'pressure') return 'Work in the background pauses until you resume it.'
  return rule.do === 'pause'
    ? 'It pauses until you resume it, unless other work uses it.'
    : 'It stops, unless other work uses it.'
}
