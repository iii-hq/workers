import type { ConfigFormProps, Host } from '@iii-dev/console-ui'
import { Eyebrow, Input, SegmentedControl } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import { kindWord } from './model'
import { type Can, canOf, effectOf, runs } from './rules'
import type { Policy } from './types'

type Json = Record<string, unknown>
const obj = (v: unknown): Json => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Json) : {})

const GIB = 1024 ** 3
const ACTIONS = [
  { value: 'notify', label: 'Tell me', icon: false as const },
  { value: 'ask', label: 'Ask me', icon: false as const },
  { value: 'pause', label: 'Pause it', icon: false as const },
  { value: 'stop', label: 'Stop it', icon: false as const },
]
const WHEN: Record<string, string> = {
  budget_exceeded: 'Passes its budget',
  idle_timeout: 'Sits idle too long',
  max_duration: 'Runs too long',
  failed: 'Fails',
  pressure: 'Machine under pressure',
  diverged: 'Drifts from what was asked',
}

/** A number field: empty means no limit. */
function Limit({ label, hint, value, unit, onChange }: { label: string; hint?: string; value: number | null; unit: string; onChange: (next: number | null) => void }) {
  return (
    <label className="cp-ui-field">
      <span className="cp-ui-weight">{label}</span>
      {hint && <span className="cp-ui-meta">{hint}</span>}
      <span className="cp-ui-hrow is-tight">
        <Input
          inputMode="decimal"
          value={value == null ? '' : String(value)}
          placeholder="No limit"
          onChange={(text: string) => {
            const n = Number.parseFloat(text)
            onChange(text.trim() === '' || Number.isNaN(n) || n < 0 ? null : n)
          }}
        />
        <span className="cp-ui-meta">{unit}</span>
      </span>
    </label>
  )
}

/** The budget and rules of this machine (A7, "Edit budget"). Everything left empty is no limit. */
export function PoliciesForm({ host, value, onChange }: ConfigFormProps & { host: Host }) {
  const [can, setCan] = useState<Can>(null)
  useEffect(() => {
    let gone = false
    host.iii
      .call<{ providers: Parameters<typeof canOf>[0] }>('control-plane::providers::list', {})
      .then((r) => !gone && setCan(canOf(r.providers)))
      // Not known: what may not run stays out, and nothing is said of what is saved.
      .catch(() => undefined)
    return () => {
      gone = true
    }
  }, [host])
  const config = obj(value)
  const budgets = obj(config.budgets)
  const machine = obj(budgets.machine)
  const kinds = obj(budgets.kinds)
  const session = obj(kinds['agent.session'])
  const concurrent = obj(machine.max_concurrent)
  const policies = (Array.isArray(config.policies) ? config.policies : []) as Policy[]
  const set = (patch: Json) => onChange({ ...config, ...patch } as never)
  const setMachine = (patch: Json) => set({ budgets: { ...budgets, machine: { ...machine, ...patch } } })
  const setSession = (patch: Json) => set({ budgets: { ...budgets, kinds: { ...kinds, 'agent.session': { ...session, ...patch } } } })
  const reserve = typeof machine.reserve_memory_bytes === 'number' ? machine.reserve_memory_bytes / GIB : null
  const builds = typeof concurrent.build === 'number' ? concurrent.build : null
  return (
    <div className="cp-ui-col">
      <Eyebrow>Machine</Eyebrow>
      <Limit label="Memory kept free" hint="New work waits when less than this is free." value={reserve} unit="GiB" onChange={(n) => setMachine({ reserve_memory_bytes: n == null ? null : Math.round(n * GIB) })} />
      <Limit label="Builds at once" hint="The next one waits its turn." value={builds} unit="builds" onChange={(n) => setMachine({ max_concurrent: { ...concurrent, build: n == null ? null : Math.round(n) } })} />
      <Eyebrow>Agent sessions</Eyebrow>
      <Limit label="Cost per session" value={typeof session.max_cost_usd === 'number' ? session.max_cost_usd : null} unit="USD" onChange={(n) => setSession({ max_cost_usd: n })} />
      <Limit label="Longest run" value={typeof session.max_duration_s === 'number' ? session.max_duration_s / 60 : null} unit="minutes" onChange={(n) => setSession({ max_duration_s: n == null ? null : Math.round(n * 60) })} />
      <Eyebrow>Rules</Eyebrow>
      {policies.map((rule, index) => (
        <div key={`${String(rule.when)}-${index}`} className="cp-ui-col">
          <span className="cp-ui-weight">
            {WHEN[String(rule.when)] ?? String(rule.when)}
            {rule.kinds?.length > 0 ? ` · ${rule.kinds.map(kindWord).join(', ')}` : ''}
          </span>
          <SegmentedControl<string>
            aria-label={`What to do when ${WHEN[String(rule.when)] ?? String(rule.when)}`}
            variant="tabs"
            value={String(rule.do)}
            onChange={(next) => set({ policies: policies.map((p, i) => (i === index ? { ...p, do: next } : p)) })}
            // What is saved stays in sight, also when it cannot run.
            options={ACTIONS.filter((a) => a.value === rule.do || runs(rule, a.value, can)).map((a) => (can && !runs(rule, a.value, can) ? { ...a, label: `${a.label} · can't run` } : a))}
          />
          <span className="cp-ui-meta">{effectOf(rule, can)}</span>
        </div>
      ))}
    </div>
  )
}
