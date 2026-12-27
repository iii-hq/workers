import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  Checkbox,
  ConfirmDialog,
  EmptyState,
  Eyebrow,
  IconButton,
  Input,
  Kbd,
  Panel,
  SearchField,
  SegmentedControl,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import {
  Braces,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  FileText,
  KeyRound,
  Lock,
  MoreHorizontal,
  Plus,
} from '@iii-workers/icons'
import { Fragment, type ReactNode, useId, useState } from 'react'
import { cloudWrite, useCloud } from './api'
import { clock } from './asked'
import { ConfigHistory, useConfigVersions } from './ConfigHistory'
import * as cl from './cloud'
import { useActions } from './hub'
import { inWorkspace, OpenInIde } from './ide'
import { isDatabaseVar, plainMessage, plural, projectName, servingDeploy, when } from './model'
import { ErrorPanel, Mono, Notice, useDraft } from './parts'
import type { EnvTabProps } from './route'
import { SecretEntry, ValueField } from './SecretEntry'
import type { SecretRequest, Status, Values, WorkerError } from './types'
import { isVariableName, ReadOnly, useValues, ValuesDialog } from './ValuesEditor'
import { useWorkerConfig, WorkerConfig } from './WorkerConfig'

/* ── what iii cloud answers (cloud-v1.yaml: Variable) ── */

type CloudVariable = {
  name: string
  type: 'secret' | 'variable' | 'builtin'
  value: string | null
  status: 'set' | 'missing' | 'empty_default'
  required_by: string[]
  applies: string | null
  updated_at: string | null
}

type Ctx = { host: Host; status: Status; envId: string; envName: string }
type Ask = { title: string; description: string; label: string; tone?: 'danger'; run: () => Promise<void> }
type Kind = 'secret' | 'variable'

const and = (xs: string[]) => (xs.length < 2 ? (xs[0] ?? '') : `${xs.slice(0, -1).join(', ')} and ${xs.at(-1)}`)
const enc = encodeURIComponent

/** `after_restart:app,jobs` → the groups that read the value when they restart. */
const groupsOf = (applies: string | null | undefined) =>
  applies?.startsWith('after_restart:') ? applies.slice('after_restart:'.length).split(',').filter(Boolean) : []

/** One cloud write at a time: the busy key and the cloud's error, its 403 message kept. */
function useWrite() {
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<WorkerError | null>(null)
  const run = async (key: string, write: () => Promise<unknown>) => {
    setBusy(key)
    setError(null)
    try {
      await write()
      return true
    } catch (err) {
      setError({ code: errorCode(err) ?? 'ERROR', message: errorMessage(err) })
      return false
    } finally {
      setBusy(null)
    }
  }
  return { busy, error, run }
}

const restartKey = (envId: string, v: CloudVariable) => `restart:${envId}:${v.name}:${v.updated_at}`

/* ── the rows: every name once ──────────────────────────────────────── */

type Row = {
  name: string
  /** `managed`: iii cloud fills it in (a database URL, a built-in). */
  kind: Kind | 'managed'
  /** A managed name that is a database binding (the item's `database` flag), not another name iii cloud sets. */
  database?: boolean
  set: boolean
  /** The file defaults it, so the environment deploys without it. */
  optional: boolean
  /** A variable's value, never a secret's. */
  value: string | null
  updated: string | null
  /** `undefined`: not known (iii cloud's list was not read). */
  applies?: string | null
  required_by: string[]
  containers: string[]
  default: string | null
  /** An env url can fill it (this environment's address). */
  address: boolean
  request?: SecretRequest
}

/**
 * Every name once: the ones the compose file reads (file order), then the other secrets and variables of
 * the environment in iii cloud (else the ones the worker last read), then names only the agent asked for.
 */
function secretRows(s: Status, envId: string, values: Values | null, cloud: CloudVariable[] | null): Row[] {
  const latest = new Map<string, SecretRequest>()
  for (const r of s.secrets) if (r.environment_id === envId && !latest.has(r.name)) latest.set(r.name, r)
  const known = cloud !== null
  const list: CloudVariable[] =
    cloud ?? s.variables.map((v) => ({ ...v, value: null, applies: null, updated_at: null }))
  const byName = new Map(list.map((v) => [v.name, v]))
  const rows: Row[] = []
  const seen = new Set<string>()
  for (const i of values?.items ?? []) {
    seen.add(i.name)
    const c = byName.get(i.name)
    const set = c ? c.status === 'set' : i.in_cloud === 'set'
    rows.push({
      name: i.name,
      // A name typed from here starts as a secret; the form's Secret | Variable chooses.
      kind: i.database || c?.type === 'builtin' ? 'managed' : set ? (c?.type ?? i.type) : 'secret',
      database: i.database,
      set,
      optional: !set && i.need !== 'required',
      value: set ? (c?.value ?? i.value) : null,
      updated: c?.updated_at ?? i.updated_at,
      applies: known ? c?.applies : undefined,
      required_by: c?.required_by ?? [],
      containers: i.containers,
      default: i.default,
      address: i.suggestions.some((s) => s.source === 'env_url'),
      request: latest.get(i.name),
    })
  }
  for (const v of list) {
    // iii cloud's list is what it read of an earlier commit: a name it still wants that the compose file (the one the
    // next deploy uses) no longer reads has nothing to set. Only the names iii cloud holds stay, as set.
    if (seen.has(v.name) || (values && v.status !== 'set')) continue
    seen.add(v.name)
    rows.push({
      name: v.name,
      kind: v.type === 'builtin' ? 'managed' : v.status === 'set' ? v.type : 'secret',
      set: v.status === 'set',
      optional: v.status === 'empty_default',
      value: v.value,
      updated: v.updated_at,
      applies: known ? v.applies : undefined,
      required_by: v.required_by,
      containers: [],
      default: null,
      address: false,
      request: latest.get(v.name),
    })
  }
  for (const r of latest.values()) {
    if (seen.has(r.name)) continue
    rows.push({
      name: r.name,
      kind: 'secret',
      set: false,
      optional: false,
      value: null,
      updated: null,
      required_by: [],
      containers: [],
      default: null,
      address: false,
      request: r,
    })
  }
  return rows
}

/** The Value column of a set name: a variable's value (never a secret's, that is "stored"). */
function valueText(r: Row): ReactNode {
  if (r.kind === 'secret') return <span className="iii-cloud-set-stored">•••••••• stored</span>
  return r.value === '' ? (
    <span className="iii-cloud-desc">Left empty</span>
  ) : r.value === null ? (
    'Set'
  ) : (
    <Mono>{r.value}</Mono>
  )
}

/** When a saved value reaches the running machines. */
function takesText(r: Row): string {
  if (r.applies === undefined) return '—'
  if (r.applies === 'live') return 'live'
  const g = groupsOf(r.applies)
  return g.length ? `after a restart of ${and(g)}` : 'at the next deploy'
}

/** Who reads a name: the workers iii cloud knows, else the containers of the compose file. */
const readers = (r: Row) => (r.required_by?.length ? r.required_by : (r.containers ?? []))

/** A phone's line under a set name: "Secret · set 14:38 · after a restart of app". */
const setLine = (r: Row) =>
  [
    r.kind === 'variable' ? 'Variable' : 'Secret',
    r.kind === 'secret'
      ? `set${r.updated ? ` ${when(r.updated)}` : ''}`
      : `value ${r.value === '' ? 'empty' : (r.value ?? 'set')}`,
    takesText(r),
  ].join(' · ')

const KINDS: { value: Kind; label: string }[] = [
  { value: 'secret', label: 'Secret' },
  { value: 'variable', label: 'Variable' },
]
const NO_WORKER = 'Not read by a worker'

/* ── the page ───────────────────────────────────────────────────────── */

/**
 * An environment's Secrets & variables: the one place that lists every name the compose file reads. Names tab: the
 * ones that need a value (typed in place, saved from the unsaved bar), then every name in a table; History tab: the
 * configuration versions. A secret's value goes only through `iii-cloud::secret::provide` (`SecretEntry`, or the
 * unsaved bar), a variable's through `api::write`, and "Set values" and "Paste a .env" through
 * `iii-cloud::values::save` (`ValuesDialog`).
 * Worker config tab: each worker's config fields, edited in place and applied from its own bar (`WorkerConfig`); the
 * History tab restores a version. Each tab owns its pending bar: Names shows values not saved, Worker config the changes
 * not applied, never both.
 */
export function EnvSettings({ host, status, narrow, paneKey, envId, go }: EnvTabProps) {
  const vars = useCloud<{ variables: CloudVariable[] }>(host, status, envId, '/variables')
  const versions = useConfigVersions(host, status, envId)
  const values = useValues(host, status, {})
  const provide = useActions(host)
  const [dismissed, setDismissed] = usePaneState<string[]>(`iii-cloud:settings-dismissed:${paneKey}`, [])
  const dismiss = (...keys: string[]) => setDismissed((d) => [...d, ...keys])
  const [confirm, setConfirm] = useState<Ask | null>(null)
  const [open, setOpen] = useState<string | null>(null)
  const [tab, setTab] = useState<'names' | 'config' | 'history'>('names')
  const wc = useWorkerConfig(host, status, envId, versions.refetch)
  const [filter, setFilter] = useState<'all' | Kind>('all')
  const [group, setGroup] = useState<'none' | 'worker'>('none')
  // The kind chosen for a name that is not set yet, or switched on one that is.
  const [kinds, setKinds] = useState<Record<string, Kind>>({})
  // What was typed in each row, kept when another row opens: a draft is never dropped without a word.
  const [typed, setTyped] = useState<Record<string, string>>({})
  const pending = Object.keys(typed).filter((n) => typed[n])
  // A typed value nobody saved yet keeps the route: leaving asks first (`useLeave` counts the drafts).
  useDraft(pending.length > 0)
  // The Secrets tab wears "N unsaved" while values wait in the bar.
  cl.useReportCounts(envId, { secrets: pending.length || undefined, unapplied: wc.unapplied || undefined })
  const forget = (...names: string[]) =>
    setTyped((t) => Object.fromEntries(Object.entries(t).filter(([k]) => !names.includes(k))))
  const [adding, setAdding] = useState(false)
  // The Set values dialog; `paste`: it opens on the Paste a .env step.
  const [dialog, setDialog] = useState<{ paste: boolean } | null>(null)
  // Optional, not set: folded while a name needs a value, until the person chooses.
  const [fold, setFold] = useState<boolean | null>(null)
  const [query, setQuery] = useState('')
  // What the last save did, said to a screen reader (and shown, so nobody has to guess).
  const [said, setSaid] = useState<ReactNode>('')
  // Why the bar's last save left some values typed.
  const [notSaved, setNotSaved] = useState<string[]>([])
  const [saving, setSaving] = useState(false)
  const c: Ctx = { host, status, envId, envName: status.project?.environment?.name ?? 'this environment' }
  const v = values.data
  const rows = secretRows(status, envId, v, vars.data?.variables ?? null)
  const readOnly = !!v && v.save !== 'ok'
  const loading = (vars.loading && !vars.data) || (values.loading && !v)
  // iii cloud did not answer: the names the file reads, with no state (nothing is guessed).
  const unanswered = !!vars.error
  const q = query.trim().toLowerCase()
  const kindOf = (r: Row): Kind => kinds[r.name] ?? (r.set && r.kind !== 'managed' ? r.kind : 'secret')
  const found = (xs: Row[]) =>
    xs.filter((r) => r.name.toLowerCase().includes(q) && (filter === 'all' || kindOf(r) === filter))
  const listed = rows.filter((r) => r.kind !== 'managed')
  const needs = found(listed.filter((r) => !r.set && !r.optional))
  const done = found(listed.filter((r) => r.set))
  const optional = found(listed.filter((r) => !r.set && r.optional))
  const nNeeds = listed.filter((r) => !r.set && !r.optional).length
  const optionalOpen = fold ?? false
  // iii cloud's own names: one line, the database it made named apart from the ones it fills at each deploy.
  const databases = rows.filter((r) => r.kind === 'managed' && r.database)
  const builtins = rows.filter((r) => r.kind === 'managed' && !r.database)
  const reads = rows.find((r) => r.set && r.required_by.length > 0)
  const none = listed.length === 0

  const finish = (say?: ReactNode) => {
    if (say) setSaid(say)
    setOpen(null)
    vars.refetch()
    values.refetch()
  }
  /** Run `run` now, or after the person agrees to drop what they typed. */
  const discard = (has: boolean, run: () => void) =>
    has
      ? setConfirm({
          title: 'Discard what you typed?',
          description: "It isn't saved, and it's gone once you discard it.",
          label: 'Discard',
          tone: 'danger',
          run: async () => run(),
        })
      : run()
  const toggle = (r: Row) => setOpen(open === r.name ? null : r.name)
  const label = (r: Row) => (!r.set ? 'Set' : r.kind === 'secret' ? 'Replace' : 'Edit')
  const setValue = (name: string, value: string) => setTyped((t) => ({ ...t, [name]: value }))

  /** Save what the bar holds: each secret through `secret::provide`, each variable with PUT; what fails stays typed. */
  const saveTyped = async () => {
    setSaving(true)
    setNotSaved([])
    const refused: string[] = []
    const saved: string[] = []
    for (const r of listed.filter((x) => typed[x.name])) {
      const value = typed[r.name]
      try {
        if (kindOf(r) === 'variable') {
          await cloudWrite(host, status, envId, 'PUT', `/variables/${enc(r.name)}`, { type: 'variable', value })
          saved.push(r.name)
        } else {
          const out = await provide.call<SecretRequest>(
            'provide',
            'iii-cloud::secret::provide',
            r.request?.state === 'waiting'
              ? { request_id: r.request.id, value }
              : {
                  name: r.name,
                  description:
                    r.request?.description ||
                    (r.required_by.length ? `Read by ${and(r.required_by)}.` : 'Set on the Secrets & variables page.'),
                  value,
                  ...(status.project?.environment?.id ? { environment_id: status.project.environment.id } : {}),
                },
          )
          if (out && (out.state === 'set' || out.cloud === 'set')) saved.push(r.name)
          else refused.push(`${r.name}: ${out?.error ? plainMessage(out.error) : "iii cloud didn't take it."}`)
        }
      } catch (err) {
        refused.push(`${r.name}: ${errorMessage(err)}`)
      }
    }
    forget(...saved)
    setNotSaved(refused)
    setSaving(false)
    finish(saved.length ? `${plural(saved.length, 'value')} saved.` : undefined)
  }

  const remove = (r: Row) =>
    r.set ? (
      <span className="iii-cloud-set-del">
        {r.required_by.length ? (
          <span className="iii-cloud-desc">{`${and(r.required_by)} reads it, so it can't be deleted`}</span>
        ) : null}
        <Button
          risky={false}
          variant="destructive"
          disabled={r.required_by.length > 0}
          onClick={() =>
            setConfirm({
              title: `Delete ${r.name} from ${c.envName}?`,
              description: `${r.name} is removed from iii cloud for ${c.envName}. This can't be undone.`,
              label: 'Delete',
              tone: 'danger',
              run: async () => {
                await cloudWrite(host, status, envId, 'DELETE', `/variables/${enc(r.name)}?confirm=${enc(r.name)}`)
                finish(`${r.name} deleted.`)
              },
            })
          }
        >
          Delete
        </Button>
      </span>
    ) : null
  /** The row opens in place: Secret or Variable, then the field for the kind chosen; Delete says why it is off. */
  const form = (r: Row) => {
    const kind = kindOf(r)
    const cancel = () =>
      discard(!!typed[r.name], () => {
        forget(r.name)
        setOpen(null)
      })
    return (
      <div className="iii-cloud-set-form">
        <cl.Segmented
          label={`Kind of ${r.name}`}
          value={kind}
          onChange={(k) => setKinds((m) => ({ ...m, [r.name]: k }))}
          options={KINDS}
        />
        {kind === 'secret' ? (
          <SecretEntry
            key={`secret:${r.name}`}
            host={host}
            status={status}
            name={r.name}
            why={
              r.request?.description ||
              (r.required_by.length ? `Read by ${and(r.required_by)}.` : 'Set on the Secrets & variables page.')
            }
            request={r.request?.state === 'waiting' ? r.request : undefined}
            value={typed[r.name]}
            onValue={(x) => setValue(r.name, x)}
            onSaved={(note) => {
              forget(r.name)
              finish(note)
            }}
            extra={
              <>
                <Button variant="secondary" onClick={cancel}>
                  Cancel
                </Button>
                {remove(r)}
              </>
            }
          />
        ) : (
          <VariableForm
            key={`variable:${r.name}`}
            c={c}
            name={r.name}
            initial={r.kind === 'variable' ? (r.value ?? '') : ''}
            value={typed[r.name]}
            onValue={(x) => setValue(r.name, x)}
            onCancel={cancel}
            onSaved={() => {
              forget(r.name)
              finish(`${r.name} saved.`)
            }}
            extra={remove(r)}
          />
        )}
      </div>
    )
  }

  const errorNotice = (headline: string, detail: string, retry: () => void) => (
    <cl.ReadError headline={headline} detail={detail} retry={retry} />
  )

  /** A phone's row: 44 px, the name and a line under it; it opens its own form. */
  const phoneRow = (r: Row, line: string) => (
    <Fragment key={r.name}>
      <button
        type="button"
        className="iii-cloud-set-prow"
        disabled={readOnly}
        aria-label={`${label(r)} ${r.name}`}
        aria-expanded={open === r.name}
        onClick={() => toggle(r)}
      >
        <span className="iii-cloud-set-ptext">
          <Mono>{r.name}</Mono>
          <span className="iii-cloud-desc">{line}</span>
        </span>
        <ChevronRight aria-hidden />
      </button>
      {open === r.name ? form(r) : null}
    </Fragment>
  )

  /** Who reads a name, as chips. */
  const chips = (r: Row) =>
    readers(r).length ? (
      <span className="iii-cloud-set-chips">
        {readers(r).map((w) => (
          <cl.Chip key={w}>{w}</cl.Chip>
        ))}
      </span>
    ) : (
      <span className="iii-cloud-desc">—</span>
    )

  /** A name that needs a value: who reads it and why, its kind, and the field. What is typed waits in the bar. */
  const needRow = (r: Row) => {
    const kind = kindOf(r)
    const id = `need-${r.name}`
    const why =
      r.request?.state === 'waiting'
        ? `Asked by your agent${r.request.description ? `: ${r.request.description}` : ''}`
        : r.address
          ? "can be this environment's address"
          : `no default in your compose file`
    return (
      <div key={r.name} className="iii-cloud-set-need">
        <div className="iii-cloud-set-needtext">
          <Mono>{r.name}</Mono>
          <span className="iii-cloud-desc iii-cloud-set-why">
            {readers(r).length ? (
              <>
                read by {chips(r)} · {why}
              </>
            ) : (
              <>a worker needs it · {why}</>
            )}
          </span>
        </div>
        <cl.Segmented
          label={`Kind of ${r.name}`}
          value={kind}
          onChange={(k) => setKinds((m) => ({ ...m, [r.name]: k }))}
          options={KINDS}
        />
        <div className="iii-cloud-set-needfield">
          <label className="iii-cloud-sr" htmlFor={id}>
            {r.name}
          </label>
          {readOnly ? null : kind === 'secret' ? (
            <ValueField id={id} value={typed[r.name] ?? ''} onChange={(x) => setValue(r.name, x)} />
          ) : (
            <Input id={id} value={typed[r.name] ?? ''} onChange={(x) => setValue(r.name, x)} autoComplete="off" />
          )}
        </div>
      </div>
    )
  }

  const needsCard = needs.length ? (
    <cl.Panel
      tone="warn"
      title="Needs a value"
      count={needs.length}
      className="iii-cloud-set-needs"
      role="region"
      aria-label="Needs a value"
      after={narrow ? undefined : `${c.envName}'s next deploy waits for these; the check asks for them too`}
      end={
        <Button size="sm" variant="secondary" disabled={readOnly || !v} onClick={() => setDialog({ paste: false })}>
          {`Set ${plural(nNeeds, 'value')}`}
        </Button>
      }
      flush
    >
      {needs.map(needRow)}
    </cl.Panel>
  ) : null

  const rowBody = (r: Row) => (
    <Fragment key={r.name}>
      <TableRow>
        <TableCell>
          <span className="iii-cloud-set-name">
            {r.kind === 'secret' ? <Lock aria-label="Secret" /> : <Braces aria-label="Variable" />}
            <Mono>{r.name}</Mono>
          </span>
        </TableCell>
        <TableCell>
          <span className="iii-cloud-set-value">
            {valueText(r)}
            <button
              type="button"
              className="iii-cloud-val-link"
              disabled={readOnly}
              aria-label={`${label(r)} ${r.name}`}
              aria-expanded={open === r.name}
              onClick={() => toggle(r)}
            >
              {label(r)}
            </button>
          </span>
        </TableCell>
        <TableCell>{chips(r)}</TableCell>
        <TableCell>
          <span className="iii-cloud-desc iii-cloud-mono iii-cloud-set-meta">{takesText(r)}</span>
        </TableCell>
        <TableCell>
          <span className="iii-cloud-desc iii-cloud-mono iii-cloud-set-meta">{r.updated ? when(r.updated) : '—'}</span>
        </TableCell>
        <TableCell>
          <IconButton
            label={`Actions for ${r.name}`}
            variant="ghost"
            aria-expanded={open === r.name}
            disabled={readOnly}
            onClick={() => toggle(r)}
          >
            <MoreHorizontal />
          </IconButton>
        </TableCell>
      </TableRow>
      {open === r.name ? (
        <TableRow>
          <TableCell colSpan={6}>{form(r)}</TableCell>
        </TableRow>
      ) : null}
    </Fragment>
  )

  const workerOf = (r: Row) => readers(r)[0] ?? NO_WORKER
  const grouped = group === 'worker' ? [...new Set(done.map(workerOf))].sort() : [null]
  const table = done.length ? (
    narrow ? (
      <div>{done.map((r) => phoneRow(r, setLine(r)))}</div>
    ) : (
      <TableViewport>
        <Table inset className="iii-cloud-table">
          <TableHeader>
            <TableRow>
              <TableHead>
                <Eyebrow>Name</Eyebrow>
              </TableHead>
              <TableHead>
                <Eyebrow>Value</Eyebrow>
              </TableHead>
              <TableHead>
                <Eyebrow>Read by</Eyebrow>
              </TableHead>
              <TableHead>
                <Eyebrow>Applies</Eyebrow>
              </TableHead>
              <TableHead>
                <Eyebrow>Updated</Eyebrow>
              </TableHead>
              <TableHead />
            </TableRow>
          </TableHeader>
          <TableBody>
            {grouped.map((g) => (
              <Fragment key={g ?? 'all'}>
                {g === null ? null : (
                  <TableRow>
                    <TableCell colSpan={6} className="iii-cloud-set-group">
                      <Eyebrow>{g}</Eyebrow>
                    </TableCell>
                  </TableRow>
                )}
                {done.filter((r) => g === null || workerOf(r) === g).map(rowBody)}
              </Fragment>
            ))}
          </TableBody>
        </Table>
      </TableViewport>
    )
  ) : null

  const optionalFold = optional.length ? (
    <div className="iii-cloud-set-optional">
      <button
        type="button"
        className="iii-cloud-set-fold"
        aria-expanded={optionalOpen}
        onClick={() => setFold(!optionalOpen)}
      >
        {optionalOpen ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
        <Eyebrow>Optional · not set</Eyebrow>
        <cl.Count>{optional.length}</cl.Count>
        <span className="iii-cloud-desc iii-cloud-set-foldnames">
          {optional
            .slice(0, 3)
            .map((r) => r.name)
            .join(', ')}
          {optional.length > 3 ? ` and ${optional.length - 3} more` : ''}
        </span>
      </button>
      {optionalOpen ? (
        narrow ? (
          optional.map((r) => phoneRow(r, 'optional'))
        ) : (
          <>
            <p className="iii-cloud-desc iii-cloud-set-foldnote">
              {`Your compose file gives each ${optional.every((r) => !r.default) ? 'an empty default' : 'a default'}: ${c.envName} deploys without them`}
            </p>
            <div className="iii-cloud-set-grid">
              {optional.map((r) => (
                <div key={r.name} className="iii-cloud-set-cell">
                  <Mono>{r.name}</Mono>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={readOnly}
                    aria-label={`Set ${r.name}`}
                    aria-expanded={open === r.name}
                    onClick={() => toggle(r)}
                  >
                    Set
                  </Button>
                </div>
              ))}
            </div>
            {optional.find((r) => r.name === open) ? form(optional.find((r) => r.name === open) as Row) : null}
          </>
        )
      ) : null}
    </div>
  ) : null

  const names = v?.items.map((i) => i.name) ?? rows.map((r) => r.name)
  const dbLine = databases.length ? `${databases.map((r) => r.name).join(', ')} (the database it made)` : ''
  const deployLine = builtins.length
    ? `at each deploy ${builtins
        .slice(0, 2)
        .map((r) => r.name)
        .join(', ')}${builtins.length > 2 ? ` and ${builtins.length - 2} more` : ''}`
    : ''
  const ownLine =
    databases.length || builtins.length ? (
      <p className="iii-cloud-set-iii">
        <Lock aria-hidden />
        <Eyebrow>Set by iii cloud</Eyebrow>
        <cl.Count>{databases.length + builtins.length}</cl.Count>
        <span className="iii-cloud-desc iii-cloud-mono">{[dbLine, deployLine].filter(Boolean).join(' and ')}</span>
      </p>
    ) : null

  // The names: Needs a value, the filter row, the table (set names, optional folded, iii cloud's own in one row).
  const namesTab = (
    <>
      {needsCard}
      <div className="iii-cloud-set-bar">
        <span className="iii-cloud-slashfield iii-cloud-set-searchbox" data-slash="own">
          <SearchField
            className="iii-cloud-set-search"
            value={query}
            onChange={setQuery}
            placeholder="Filter names or values"
            aria-label="Find a name"
          />
          <Kbd>/</Kbd>
        </span>
        <cl.FilterTabs
          label="Kind"
          value={filter}
          onChange={setFilter}
          options={[
            { value: 'all', label: 'All', count: listed.length },
            { value: 'secret', label: 'Secrets', count: listed.filter((r) => kindOf(r) === 'secret').length },
            { value: 'variable', label: 'Variables', count: listed.filter((r) => kindOf(r) === 'variable').length },
          ]}
        />
        <span className="iii-cloud-set-groupby">
          <span className="iii-cloud-desc">Group by</span>
          <cl.Segmented
            label="Group by"
            value={group}
            onChange={setGroup}
            options={[
              { value: 'none', label: 'None' },
              { value: 'worker', label: 'Worker' },
            ]}
          />
        </span>
      </div>
      {table || optionalFold || ownLine ? (
        <cl.Panel
          role="region"
          aria-label="Names"
          flush
          foot={
            v ? (
              <>
                <Mono>{v.manifest}</Mono>{' '}
                {v.items.length ? `reads ${plural(v.items.length, 'name')}` : 'reads no names'} in {c.envName}
                <OpenInIde
                  host={host}
                  context={{
                    type: 'file',
                    path: inWorkspace(
                      status,
                      v.manifest,
                      v.read_from === 'checkout' ? status.project?.path : undefined,
                    ),
                  }}
                  what={v.manifest}
                />
              </>
            ) : undefined
          }
        >
          {table}
          {optionalFold}
          {ownLine}
        </cl.Panel>
      ) : null}
      {q || filter !== 'all' ? (
        !needs.length && !done.length && !optional.length ? (
          <p className="iii-cloud-desc">
            {q ? `No name has “${query.trim()}” in it.` : `No ${filter === 'secret' ? 'secret' : 'variable'} here.`}
          </p>
        ) : null
      ) : null}
    </>
  )

  const phone = narrow ? '' : undefined
  return (
    <div className="iii-cloud-set" data-narrow={phone}>
      <cl.PageHead
        eyebrow={`${projectName(status)} · ${c.envName}`}
        title="Secrets & variables"
        sub={
          // With names the file's line is the Names panel's foot; with none there is no panel to hold it.
          v && !v.items.length ? (
            <>
              <Mono>{v.manifest}</Mono> reads no names in {c.envName}{' '}
              <OpenInIde
                host={host}
                context={{
                  type: 'file',
                  path: inWorkspace(status, v.manifest, v.read_from === 'checkout' ? status.project?.path : undefined),
                }}
                what={v.manifest}
              />
            </>
          ) : undefined
        }
        actions={
          <>
            <Button variant="secondary" disabled={!v || readOnly} onClick={() => setDialog({ paste: true })}>
              <FileText aria-hidden />
              Paste a .env
            </Button>
            <Button variant="primary" disabled={readOnly} aria-expanded={adding} onClick={() => setAdding(!adding)}>
              <Plus aria-hidden />
              Add name
            </Button>
          </>
        }
      />
      <cl.ScopeTabs
        label="Secrets & variables views"
        value={tab}
        onChange={setTab}
        tabs={[
          { value: 'names', label: 'Names', count: listed.length },
          {
            value: 'config',
            label: 'Worker config',
            count: wc.unapplied ? `${wc.unapplied} unapplied` : wc.view ? wc.fields : undefined,
            tone: wc.unapplied ? 'warn' : undefined,
          },
          { value: 'history', label: 'History', count: versions.data?.versions.length },
        ]}
      />
      {tab === 'config' ? (
        <WorkerConfig wc={wc} envName={c.envName} narrow={narrow} />
      ) : tab === 'history' ? (
        <ConfigHistory
          host={host}
          status={status}
          envId={envId}
          envName={c.envName}
          narrow={narrow}
          go={go}
          list={versions}
          current={wc.view?.version ?? null}
          pending={wc.unapplied > 0}
          onRestored={() => {
            wc.config.refetch()
            versions.refetch()
          }}
        />
      ) : (
        <>
          {v && readOnly ? <ReadOnly host={host} status={status} values={v} /> : null}
          <Restart c={c} vars={vars.data?.variables ?? []} dismissed={dismissed} dismiss={dismiss} ask={setConfirm} />
          <Asked c={c} />
          {values.error
            ? errorNotice(`Couldn't read the names your compose file reads`, plainMessage(values.error), values.refetch)
            : null}
          {adding ? (
            <cl.Panel title="Add a name" className="iii-cloud-set-add">
              <AddForm
                c={c}
                discard={discard}
                onClose={() => setAdding(false)}
                onSaved={(say) => {
                  setAdding(false)
                  finish(say)
                }}
                onSecretSaved={(say) => {
                  setSaid(say)
                  vars.refetch()
                  values.refetch()
                }}
              />
            </cl.Panel>
          ) : null}
          {unanswered
            ? errorNotice(
                `Couldn't read ${c.envName}'s secrets and variables from iii cloud`,
                `${plainMessage(vars.error as WorkerError)} The names below are the ones your compose file reads; whether each is set shows once iii cloud answers.`,
                vars.refetch,
              )
            : null}
          {loading && none ? (
            <cl.Panel title="Secrets & variables" role="region" aria-label="Secrets & variables" flush>
              <cl.SkelRows rows={4} />
            </cl.Panel>
          ) : unanswered ? (
            names.length ? (
              <cl.Panel
                title="Names your compose file reads"
                count={names.length}
                role="region"
                aria-label="Names your compose file reads"
              >
                <div className="iii-cloud-set-chips">
                  {names.slice(0, 6).map((n) => (
                    <cl.Chip key={n}>
                      <Mono>{n}</Mono>
                    </cl.Chip>
                  ))}
                  {names.length > 6 ? <span className="iii-cloud-desc">{`and ${names.length - 6} more`}</span> : null}
                </div>
              </cl.Panel>
            ) : null
          ) : none && (values.error || !v) ? (
            // The read failed: the notice above says so; "none yet" would be a guess.
            <p className="iii-cloud-desc">The list can't be shown until iii cloud has been read.</p>
          ) : none ? (
            <Panel className="iii-cloud-panel" role="region" aria-label="Secrets & variables">
              <EmptyState
                icon={KeyRound}
                title={`No secrets or variables in ${c.envName}`}
                description={`A name your compose file reads as \${NAME} shows here when you push it. You can set one for ${c.envName} now, or bring several from a .env file.`}
                actions={[
                  { label: 'Add a name', onClick: () => setAdding(true) },
                  { label: 'Paste a .env', onClick: () => setDialog({ paste: true }) },
                ]}
              />
            </Panel>
          ) : (
            namesTab
          )}
          <p className="iii-cloud-desc" role="status">
            {said}
          </p>
          {notSaved.length ? (
            <Notice variant="alert" headline="Not saved" detail={`${notSaved.join(' ')} They stay typed here.`} />
          ) : null}
          {provide.error ? <ErrorPanel error={provide.error} /> : null}
          <p className="iii-cloud-desc iii-cloud-set-note">
            Secret values are never shown, here or in iii cloud.
            {reads ? ` A name a worker reads can't be deleted: ${and(reads.required_by)} reads ${reads.name}.` : ''}
          </p>
        </>
      )}
      {tab === 'names' && pending.length ? (
        <section className="iii-cloud-set-unsaved" aria-label="Unsaved values">
          <cl.Dot tone="warn" />
          <b>{`${plural(pending.length, 'value')} not saved`}</b>
          <span className="iii-cloud-set-unames">
            {pending.slice(0, 3).map((n) => (
              <Mono key={n}>{n}</Mono>
            ))}
            {pending.length > 3 ? <span className="iii-cloud-desc">{`and ${pending.length - 3} more`}</span> : null}
          </span>
          <Button variant="ghost" size="sm" disabled={saving} onClick={() => forget(...pending)}>
            Discard
          </Button>
          <Button variant="primary" size="sm" disabled={saving} onClick={() => void saveTyped()}>
            {`Save ${plural(pending.length, 'value')}`}
          </Button>
        </section>
      ) : null}
      {dialog && v ? (
        <ValuesDialog
          host={host}
          status={status}
          narrow={narrow}
          manifest={v.manifest}
          read={values}
          paste={dialog.paste}
          onClose={() => setDialog(null)}
          // A save that was partly refused still wrote some names: read them again when the dialog closes.
          onChanged={() => {
            vars.refetch()
            values.refetch()
          }}
          onSaved={() => finish('Values saved.')}
        />
      ) : null}
      <ConfirmDialog
        open={confirm !== null}
        onOpenChange={(o) => (o ? undefined : setConfirm(null))}
        title={confirm?.title ?? ''}
        description={confirm?.description}
        confirmLabel={confirm?.label}
        tone={confirm?.tone}
        onConfirm={() => confirm?.run()}
      />
    </div>
  )
}

/* ── what became of the agent's asks ────────────────────────────────── */

/** Why a saved value did not reach the run's `.env`, as the worker recorded it. */
export function localSkipped(why: SecretRequest['local_skipped']): string {
  switch (why) {
    case 'tracked':
      return 'The file is tracked by git, so the value stays in iii cloud only.'
    case 'no_repository':
      return "This copy isn't a git repository, so the .env can't be known to stay out of git: the value stays in iii cloud only."
    case 'not_read':
      return "The run here doesn't read this name, so the value stays in iii cloud only."
    case 'multi_line':
      return "A value of several lines can't go in a .env: it stays in iii cloud only."
    case 'copied':
      return 'Copied inside iii cloud from another environment: no value passed through this machine.'
    case 'vault':
      return "Read through the secrets worker: iii cloud gives it to that worker's vault, and the run here takes it from your secrets worker, not a .env."
    case 'write_failed':
      return "The .env couldn't be written; the value is in iii cloud."
    default:
      return 'The value stays in iii cloud only.'
  }
}

function Asked({ c }: { c: Ctx }) {
  const mine = c.status.secrets.filter((r) => r.environment_id === c.envId)
  return (
    <>
      {mine
        .filter((r) => r.state === 'set' && r.local === 'skipped')
        .map((r) => (
          <Notice
            key={r.id}
            variant="info"
            headline={`${r.name}: not written to .env`}
            detail={localSkipped(r.local_skipped)}
          />
        ))}
      {mine.map((r) =>
        r.state === 'failed' && r.error ? (
          <ErrorPanel
            key={r.id}
            error={{ ...r.error, message: `${r.name}: ${plainMessage(r.error)}`, code: 'SECRET' }}
          />
        ) : null,
      )}
    </>
  )
}

/* ── a value changed after the serving deployment started ───────────── */

function Restart({
  c,
  vars,
  dismissed,
  dismiss,
  ask,
}: {
  c: Ctx
  vars: CloudVariable[]
  dismissed: string[]
  dismiss: (...keys: string[]) => void
  ask: (a: Ask) => void
}) {
  const serving = servingDeploy(c.status, c.envId)
  const since = serving ? Date.parse(serving.created_at) : Number.NaN
  const changed = vars.filter(
    (v) =>
      groupsOf(v.applies).length > 0 &&
      !!v.updated_at &&
      Date.parse(v.updated_at) > since &&
      !dismissed.includes(restartKey(c.envId, v)),
  )
  if (!changed.length) return null
  const names = changed.map((v) => v.name)
  const groups = [...new Set(changed.flatMap((v) => groupsOf(v.applies)))]
  const many = groups.length > 1
  const at = changed
    .map((v) => v.updated_at as string)
    .sort()
    .at(-1) as string
  const done = () => dismiss(...changed.map((v) => restartKey(c.envId, v)))
  return (
    <Notice
      variant="info"
      headline={`${and(names)} changed at ${clock(at)}`}
      detail={`The ${and(groups)} ${many ? 'groups keep' : 'group keeps'} the old ${names.length > 1 ? 'values' : 'value'} until ${many ? 'they restart' : 'it restarts'}. The next deploy restarts ${many ? 'them' : 'it'} too.`}
      action={
        <span className="iii-cloud-row">
          <Button
            size="sm"
            variant="primary"
            onClick={() =>
              ask({
                title: `Restart ${and(groups)} on ${c.envName}?`,
                description: `${and(groups)} ${many ? 'restart and read' : 'restarts and reads'} the new ${names.length > 1 ? 'values' : 'value'}.`,
                label: 'Restart',
                run: async () => {
                  for (const g of groups) {
                    await cloudWrite(c.host, c.status, c.envId, 'POST', `/machines/groups/${enc(g)}/restart`)
                  }
                  done()
                },
              })
            }
          >
            Restart {and(groups)} now
          </Button>
          <Button size="sm" variant="secondary" onClick={done}>
            Wait for the next deploy
          </Button>
        </span>
      }
    />
  )
}

/* ── forms ──────────────────────────────────────────────────────────── */

/** A variable's value, written as the person with `PUT /variables/{name}`. Never a secret: `api::write` refuses those. */
function VariableForm({
  c,
  name,
  initial,
  value: held,
  onValue,
  onCancel,
  onSaved,
  extra,
}: {
  c: Ctx
  name: string
  initial: string
  /** The typed value, kept by the caller so it outlives this form. */
  value?: string
  onValue?: (value: string) => void
  onCancel: () => void
  onSaved: () => void
  extra?: ReactNode
}) {
  const [own, setOwn] = useState(initial)
  const value = held ?? own
  const setValue = (v: string) => {
    setOwn(v)
    onValue?.(v)
  }
  const w = useWrite()
  const id = useId()
  const save = () =>
    w.run('put', async () => {
      await cloudWrite(c.host, c.status, c.envId, 'PUT', `/variables/${enc(name)}`, { type: 'variable', value })
      onSaved()
    })
  return (
    <div className="iii-cloud-secret">
      <label className="iii-cloud-sr" htmlFor={id}>
        {name}
      </label>
      <div className="iii-cloud-row">
        <div className="iii-cloud-grow">
          <Input id={id} value={value} onChange={setValue} autoComplete="off" />
        </div>
        <Button variant="primary" disabled={w.busy !== null || value === initial} onClick={() => void save()}>
          Save
        </Button>
        <Button variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
        {extra}
      </div>
      <span className="iii-cloud-psmall">Not secret: everyone on the team can read a variable's value.</span>
      {w.error ? <ErrorPanel error={w.error} /> : null}
    </div>
  )
}

/** Add: a name and its kind (a secret unless said otherwise), then the value. */
function AddForm({
  c,
  discard,
  onClose: close,
  onSaved,
  onSecretSaved,
}: {
  c: Ctx
  discard: (has: boolean, run: () => void) => void
  onClose: () => void
  onSaved: (say: string) => void
  onSecretSaved: (say: ReactNode) => void
}) {
  const [name, setName] = useState('')
  const [kind, setKind] = useState<Kind>('secret')
  // The value outlives a name edit and a Secret/Variable switch.
  const [value, setValue] = useState('')
  useDraft(!!value)
  // A database-shaped name is offered as the person's own database; saved as a secret that iii cloud leaves alone.
  const [own, setOwn] = useState(true)
  const onClose = () => discard(!!value, close)
  const id = useId()
  const reserved = name.startsWith('III_') || name.startsWith('IIICLOUD_')
  const ruleId = useId()
  // Why the name is not accepted, said once under the field; nothing is removed from what the person typed.
  const bad = [...new Set(name.replace(/[A-Z0-9_]/g, ''))]
  const why = !name
    ? null
    : bad.length
      ? `Not allowed in a name: ${bad.map((ch) => `“${ch}”`).join(' ')}. iii cloud takes only capital letters, digits and underscores.`
      : /^[0-9]/.test(name)
        ? "A name can't start with a digit: iii cloud takes it as a shell variable."
        : name.length > 128
          ? 'A name can have at most 128 characters.'
          : null
  return (
    <div className="iii-cloud-set-body">
      <label className="iii-cloud-lbl" htmlFor={id}>
        Name
      </label>
      <div className="iii-cloud-row">
        <div className="iii-cloud-grow">
          <Input
            id={id}
            value={name}
            onChange={(v) => setName(v.toUpperCase())}
            autoComplete="off"
            aria-invalid={!!why || reserved}
            aria-describedby={ruleId}
          />
        </div>
        <SegmentedControl
          variant="radio"
          aria-label="Kind"
          value={kind}
          onChange={setKind}
          options={[
            { value: 'secret', label: 'Secret', icon: false },
            { value: 'variable', label: 'Variable', icon: false },
          ]}
        />
      </div>
      <span id={ruleId} className="iii-cloud-psmall" role={why ? 'alert' : undefined}>
        {why ??
          (reserved
            ? "Names that start with III_ or IIICLOUD_ are iii cloud's own."
            : 'Capital letters, digits and underscores; it can’t start with a digit.')}
      </span>
      {!isVariableName(name) || reserved ? (
        <div className="iii-cloud-row">
          <Button variant="secondary" onClick={onClose}>
            Cancel
          </Button>
        </div>
      ) : kind === 'secret' ? (
        <>
          {isDatabaseVar(name) ? (
            <Checkbox
              label="This is my own database (outside iii cloud)"
              checked={own}
              onChange={(e) => setOwn(e.target.checked)}
            />
          ) : null}
          <SecretEntry
            key={name}
            host={c.host}
            status={c.status}
            name={name}
            why="Added on the Secrets & variables page."
            value={value}
            onValue={setValue}
            external={isDatabaseVar(name) ? own : undefined}
            onSaved={(note) => {
              setValue('')
              onSecretSaved(note)
            }}
            extra={
              <Button variant="secondary" onClick={onClose}>
                Close
              </Button>
            }
          />
        </>
      ) : (
        <VariableForm
          key={name}
          c={c}
          name={name}
          initial=""
          value={value}
          onValue={setValue}
          onCancel={onClose}
          onSaved={() => onSaved(`${name} saved.`)}
        />
      )}
    </div>
  )
}
