import type { ConfigFormProps, Host } from '@iii-dev/console-ui'
import { Eyebrow, Input, SegmentedControl, Selector } from '@iii-dev/console-ui'
import { Plus } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { kindWord } from './model'
import { type Can, canOf, DAILY, effectOf, runs } from './rules'
import type { Policy, ProjectRow } from './types'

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
function Limit({ label, hint, field, value, unit, onChange }: { label: string; hint?: string; /** The path a link goes to. */ field?: string; value: number | null; unit: string; onChange: (next: number | null) => void }) {
  return (
    <label className="cp-ui-field" data-field={field}>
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

/** The most each project spends in a day: a field for each that has a limit, and a way to add one. */
function ProjectLimits({ projects, budgets, onChange }: { projects: ProjectRow[]; budgets: Json; onChange: (key: string, usd: number | null) => void }) {
  // One that was emptied stays until the form closes: it may be on its way to another number.
  const [added, setAdded] = useState<string[]>([])
  const keys = [...new Set([...Object.keys(budgets).filter((key) => obj(budgets[key]).daily_cost_usd != null), ...added])]
  // A limit is written by the project's id, or by its name in lower case.
  const of = (key: string) => projects.find((p) => p.id === key || p.name.toLowerCase() === key)
  const others = projects.filter((p) => !keys.some((key) => of(key) === p))
  const nameOf = (key: string) => of(key)?.name || key
  return (
    <>
      <Eyebrow>Projects</Eyebrow>
      {keys
        .sort((a, b) => nameOf(a).localeCompare(nameOf(b)))
        .map((key) => {
          const usd = obj(budgets[key]).daily_cost_usd
          return (
            <Limit
              key={key}
              label={`${nameOf(key)} · cost per day`}
              value={typeof usd === 'number' ? usd : null}
              unit="USD"
              onChange={(n) => {
                setAdded((all) => (all.includes(key) ? all : [...all, key]))
                onChange(key, n)
              }}
            />
          )
        })}
      {others.length > 0 && (
        <div className="cp-ui-field">
          <Selector
            aria-label="Limit the cost per day of a project"
            value={undefined}
            options={others.map((p) => ({ value: p.id, label: p.name || p.id }))}
            onChange={(id: string) => setAdded((all) => [...all, id])}
            triggerIcon={<Plus size={16} />}
            placeholder="Limit a project"
            searchPlaceholder="Search projects"
          />
        </div>
      )}
    </>
  )
}

/** The budget and rules of this machine (A7, "Edit budget"). Everything left empty is no limit. */
export function PoliciesForm({ host, value, onChange, focusField }: ConfigFormProps & { host: Host }) {
  const [can, setCan] = useState<Can>(null)
  const [projects, setProjects] = useState<ProjectRow[]>([])
  useEffect(() => {
    let gone = false
    host.iii
      .call<{ providers: Parameters<typeof canOf>[0] }>('control-plane::providers::list', {})
      .then((r) => !gone && setCan(canOf(r.providers)))
      // Not known: what may not run stays out, and nothing is said of what is saved.
      .catch(() => undefined)
    host.iii
      .call<{ projects: ProjectRow[] }>('control-plane::projects::list', {})
      .then((r) => !gone && setProjects(r.projects))
      .catch(() => undefined)
    return () => {
      gone = true
    }
  }, [host])
  // A link to a field ("Set a limit") lands on it, once: the host says the field again at each key typed.
  const box = useRef<HTMLDivElement>(null)
  const linked = focusField?.join('.')
  useEffect(() => {
    const fields = [...(box.current?.querySelectorAll<HTMLElement>('[data-field]') ?? [])]
    const input = fields.find((f) => f.dataset.field === linked)?.querySelector('input')
    if (!input) return
    input.scrollIntoView({ block: 'center' })
    input.focus({ preventScroll: true })
  }, [linked])
  const config = obj(value)
  const budgets = obj(config.budgets)
  const machine = obj(budgets.machine)
  const kinds = obj(budgets.kinds)
  const perProject = obj(budgets.projects)
  const session = obj(kinds['agent.session'])
  const concurrent = obj(machine.max_concurrent)
  const policies = (Array.isArray(config.policies) ? config.policies : []) as Policy[]
  const set = (patch: Json) => onChange({ ...config, ...patch } as never)
  const setMachine = (patch: Json) => set({ budgets: { ...budgets, machine: { ...machine, ...patch } } })
  const setProject = (key: string, usd: number | null) => set({ budgets: { ...budgets, projects: { ...perProject, [key]: { ...obj(perProject[key]), daily_cost_usd: usd } } } })
  const setSession = (patch: Json) => set({ budgets: { ...budgets, kinds: { ...kinds, 'agent.session': { ...session, ...patch } } } })
  const reserve = typeof machine.reserve_memory_bytes === 'number' ? machine.reserve_memory_bytes / GIB : null
  const builds = typeof concurrent.build === 'number' ? concurrent.build : null
  return (
    <div className="cp-ui-col" ref={box}>
      <Eyebrow>Machine</Eyebrow>
      <Limit label="Cost per day" hint="New agents ask you first. The ones that run go on." field={DAILY.join('.')} value={typeof machine.daily_cost_usd === 'number' ? machine.daily_cost_usd : null} unit="USD" onChange={(n) => setMachine({ daily_cost_usd: n })} />
      <Limit label="Memory kept free" hint="New work waits when less than this is free." value={reserve} unit="GiB" onChange={(n) => setMachine({ reserve_memory_bytes: n == null ? null : Math.round(n * GIB) })} />
      <Limit label="Builds at once" hint="The next one waits its turn." value={builds} unit="builds" onChange={(n) => setMachine({ max_concurrent: { ...concurrent, build: n == null ? null : Math.round(n) } })} />
      <ProjectLimits projects={projects} budgets={perProject} onChange={setProject} />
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
