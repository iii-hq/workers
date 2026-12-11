import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  Checkbox,
  Chip,
  ConfirmDialog,
  EmptyState,
  Input,
  Panel,
  SearchField,
  SegmentedControl,
  Skeleton,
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
import { ChevronDown, ChevronRight, ChevronUp, CircleCheck, Cloud, KeyRound } from '@iii-workers/icons'
import { Fragment, type ReactNode, useId, useState } from 'react'
import { cloudWrite, useCloud } from './api'
import { clock } from './asked'
import { ConfigHistory } from './ConfigHistory'
import { inWorkspace, OpenInIde } from './ide'
import { isDatabaseVar, plainMessage, plural, servingDeploy, when } from './model'
import { ErrorPanel, Mono, Notice, PlaceTitle, SectionCard, useDraft } from './parts'
import type { EnvTabProps } from './route'
import { SecretEntry } from './SecretEntry'
import type { SecretRequest, Status, Values, WorkerError } from './types'
import { isVariableName, ReadOnly, useValues, ValuesDialog } from './ValuesEditor'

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

/** The Kind column: only Secret or Variable. */
const kindName = (r: Row) => (r.kind === 'variable' ? 'Variable' : 'Secret')

/** What a name that needs a value says: who reads it, and why there is no default or what can fill it. */
function needsText(r: Row, narrow = false): string {
  if (r.request?.state === 'waiting') return 'Asked by your agent: type it here.'
  const reads = r.containers.length ? `${and(r.containers)} reads it` : 'A worker needs it'
  return `${reads} · ${r.address ? "can be this environment's address" : narrow ? 'no default' : 'your compose file has no default'}`
}

/** The Value column of a set name: a variable's value, a secret's time. Never a secret's value. */
function valueText(r: Row): ReactNode {
  if (r.kind === 'secret') return `Set${r.updated ? ` ${when(r.updated)}` : ''}`
  return r.value === '' ? 'Left empty' : r.value === null ? 'Set' : <Mono>{r.value}</Mono>
}

/** When a saved value reaches the running machines. */
function takesText(r: Row): string {
  if (r.applies === undefined) return '—'
  if (r.applies === 'live') return 'live'
  const g = groupsOf(r.applies)
  return g.length ? `after ${and(g)} restart${g.length > 1 ? '' : 's'}` : 'next deploy'
}

/** A phone's line under a set name: "Secret · set 14:38 · after app restarts". */
const setLine = (r: Row) =>
  [
    kindName(r),
    r.kind === 'secret'
      ? `set${r.updated ? ` ${when(r.updated)}` : ''}`
      : `value ${r.value === '' ? 'empty' : (r.value ?? 'set')}`,
    takesText(r),
  ].join(' · ')

/* ── the page ───────────────────────────────────────────────────────── */

/**
 * An environment's Secrets & variables: the one place that lists every name the compose file reads, in three
 * groups (needs a value, set, optional). A secret's value goes only through `iii-cloud::secret::provide`
 * (`SecretEntry`), a variable's through `api::write`, and "Set values" and "Paste a .env" through
 * `iii-cloud::values::save` (`ValuesDialog`).
 */
export function EnvSettings({ host, status, narrow, paneKey, envId, go }: EnvTabProps) {
  const vars = useCloud<{ variables: CloudVariable[] }>(host, status, envId, '/variables')
  const values = useValues(host, status, {})
  const [dismissed, setDismissed] = usePaneState<string[]>(`iii-cloud:settings-dismissed:${paneKey}`, [])
  const dismiss = (...keys: string[]) => setDismissed((d) => [...d, ...keys])
  const [confirm, setConfirm] = useState<Ask | null>(null)
  const [open, setOpen] = useState<{ name: string; kind: Kind } | null>(null)
  // What was typed in each row, kept when another row opens: a draft is never dropped without a word.
  const [typed, setTyped] = useState<Record<string, string>>({})
  // A typed value nobody saved yet keeps the route: leaving asks first (`useLeave` counts the drafts).
  useDraft(Object.values(typed).some(Boolean))
  const forget = (name: string) => setTyped((t) => Object.fromEntries(Object.entries(t).filter(([k]) => k !== name)))
  const [adding, setAdding] = useState(false)
  // The Set values dialog; `paste`: it opens on the Paste a .env step.
  const [dialog, setDialog] = useState<{ paste: boolean } | null>(null)
  // Optional, not set: open while something needs a value, folded when nothing does, until the person chooses.
  const [fold, setFold] = useState<boolean | null>(null)
  const [query, setQuery] = useState('')
  // What the last save did, said to a screen reader (and shown, so nobody has to guess).
  const [said, setSaid] = useState<ReactNode>('')
  const c: Ctx = { host, status, envId, envName: status.project?.environment?.name ?? 'this environment' }
  const v = values.data
  const rows = secretRows(status, envId, v, vars.data?.variables ?? null)
  const readOnly = !!v && v.save !== 'ok'
  const loading = (vars.loading && !vars.data) || (values.loading && !v)
  // iii cloud did not answer: the names the file reads, with no state (nothing is guessed).
  const unanswered = !!vars.error
  const q = query.trim().toLowerCase()
  const found = (xs: Row[]) => xs.filter((r) => r.name.toLowerCase().includes(q))
  const listed = rows.filter((r) => r.kind !== 'managed')
  const needs = found(listed.filter((r) => !r.set && !r.optional))
  const done = found(listed.filter((r) => r.set))
  const optional = found(listed.filter((r) => !r.set && r.optional))
  const nNeeds = listed.filter((r) => !r.set && !r.optional).length
  const nSet = listed.filter((r) => r.set).length
  const nOptional = listed.filter((r) => !r.set && r.optional).length
  const optionalOpen = fold ?? nNeeds > 0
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
  const toggle = (r: Row) => setOpen(open?.name === r.name ? null : { name: r.name, kind: r.kind as Kind })
  const label = (r: Row) => (!r.set ? 'Set' : r.kind === 'secret' ? 'Replace' : 'Edit')
  const action = (r: Row, variant: 'secondary' | 'ghost' = 'secondary') => (
    <Button
      size="sm"
      variant={variant}
      disabled={readOnly}
      aria-label={`${label(r)} ${r.name}`}
      aria-expanded={open?.name === r.name}
      onClick={() => toggle(r)}
    >
      {label(r)}
    </Button>
  )
  const remove = (r: Row) =>
    r.set ? (
      <span className="iii-cloud-set-del">
        {r.required_by.length ? (
          <span className="iii-cloud-desc">{`${and(r.required_by)} reads it, so it can't be deleted`}</span>
        ) : null}
        <Button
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
    const kind = open?.kind ?? 'secret'
    const extra = (
      <>
        <Button
          variant="secondary"
          onClick={() =>
            discard(!!typed[r.name], () => {
              forget(r.name)
              setOpen(null)
            })
          }
        >
          Cancel
        </Button>
        {remove(r)}
      </>
    )
    return (
      <div className="iii-cloud-set-form">
        <SegmentedControl
          variant="radio"
          aria-label={`Kind of ${r.name}`}
          value={kind}
          onChange={(k) => setOpen({ name: r.name, kind: k })}
          options={[
            { value: 'secret', label: 'Secret', icon: false },
            { value: 'variable', label: 'Variable', icon: false },
          ]}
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
            onValue={(v) => setTyped((t) => ({ ...t, [r.name]: v }))}
            onSaved={(note) => {
              forget(r.name)
              finish(note)
            }}
            extra={extra}
          />
        ) : (
          <VariableForm
            key={`variable:${r.name}`}
            c={c}
            name={r.name}
            initial={r.kind === 'variable' ? (r.value ?? '') : ''}
            value={typed[r.name]}
            onValue={(v) => setTyped((t) => ({ ...t, [r.name]: v }))}
            onCancel={() =>
              discard(!!typed[r.name], () => {
                forget(r.name)
                setOpen(null)
              })
            }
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
  const opened = (xs: Row[]) => xs.find((r) => r.name === open?.name)

  const errorNotice = (headline: string, detail: string, retry: () => void) => (
    <Notice
      variant="warn"
      headline={headline}
      detail={detail}
      action={
        <Button size="sm" variant="secondary" onClick={retry}>
          Retry
        </Button>
      }
    />
  )

  /** A phone's row: 44 px, the name and a line under it; it opens its own form. */
  const phoneRow = (r: Row, line: string) => (
    <Fragment key={r.name}>
      <button
        type="button"
        className="iii-cloud-set-prow"
        disabled={readOnly}
        aria-label={`${label(r)} ${r.name}`}
        aria-expanded={open?.name === r.name}
        onClick={() => toggle(r)}
      >
        <span className="iii-cloud-set-ptext">
          <Mono>{r.name}</Mono>
          <span className="iii-cloud-desc">{line}</span>
        </span>
        <ChevronRight aria-hidden />
      </button>
      {open?.name === r.name ? form(r) : null}
    </Fragment>
  )

  const needsCard = needs.length ? (
    <SectionCard
      title="Needs a value"
      count={needs.length}
      sub={narrow ? undefined : `${c.envName}'s next deploy waits for these; the check asks for them too`}
      className="iii-cloud-set-needs"
      end={
        narrow ? undefined : (
          <Button size="sm" variant="primary" disabled={readOnly || !v} onClick={() => setDialog({ paste: false })}>
            {`Set ${plural(nNeeds, 'value')}`}
          </Button>
        )
      }
      flush
    >
      {narrow ? (
        <>
          {needs.map((r) => phoneRow(r, needsText(r, true)))}
          <div className="iii-cloud-set-pact">
            <Button variant="primary" disabled={readOnly || !v} onClick={() => setDialog({ paste: false })}>
              {`Set ${plural(nNeeds, 'value')}`}
            </Button>
          </div>
        </>
      ) : (
        needs.map((r) => (
          <Fragment key={r.name}>
            <div className="iii-cloud-set-row">
              <Mono>{r.name}</Mono>
              <span className="iii-cloud-desc">{needsText(r)}</span>
              {action(r)}
            </div>
            {open?.name === r.name ? form(r) : null}
          </Fragment>
        ))
      )}
    </SectionCard>
  ) : null

  const setCard = done.length ? (
    <SectionCard title="Set" count={done.length} flush>
      {narrow ? (
        done.map((r) => phoneRow(r, setLine(r)))
      ) : (
        <TableViewport>
          <Table inset className="iii-cloud-table">
            <TableHeader>
              <TableRow>
                <TableHead>Name</TableHead>
                <TableHead>Kind</TableHead>
                <TableHead>Value</TableHead>
                <TableHead>Takes effect</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {done.map((r) => (
                <Fragment key={r.name}>
                  <TableRow>
                    <TableCell>
                      <Mono>{r.name}</Mono>
                    </TableCell>
                    <TableCell>{kindName(r)}</TableCell>
                    <TableCell>
                      <span className="iii-cloud-desc">{valueText(r)}</span>
                    </TableCell>
                    <TableCell>{takesText(r)}</TableCell>
                    <TableCell>{action(r)}</TableCell>
                  </TableRow>
                  {open?.name === r.name ? (
                    <TableRow>
                      <TableCell colSpan={5}>{form(r)}</TableCell>
                    </TableRow>
                  ) : null}
                </Fragment>
              ))}
            </TableBody>
          </Table>
        </TableViewport>
      )}
    </SectionCard>
  ) : null

  const optionalCard = optional.length ? (
    <SectionCard
      title="Optional, not set"
      count={optional.length}
      sub={
        narrow
          ? undefined
          : `Your compose file gives each ${optional.every((r) => !r.default) ? 'an empty default' : 'a default'}: ${c.envName} deploys without them`
      }
      end={
        <Button size="sm" variant="ghost" aria-expanded={optionalOpen} onClick={() => setFold(!optionalOpen)}>
          {optionalOpen ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
          {optionalOpen ? 'Hide' : 'Show'}
        </Button>
      }
      flush
    >
      {optionalOpen ? (
        narrow ? (
          optional.map((r) => phoneRow(r, 'optional'))
        ) : (
          <>
            <div className="iii-cloud-set-grid">
              {optional.map((r) => (
                <div key={r.name} className="iii-cloud-set-cell">
                  <Mono>{r.name}</Mono>
                  {action(r, 'ghost')}
                </div>
              ))}
            </div>
            {opened(optional) ? form(opened(optional) as Row) : null}
          </>
        )
      ) : null}
    </SectionCard>
  ) : null

  // The three groups, or one quiet row when nothing needs a value.
  const groups = (
    <>
      {nNeeds === 0 && nSet + nOptional > 0 && !q ? (
        <div className="iii-cloud-set-quiet">
          <CircleCheck aria-hidden />
          <b>Nothing needs a value</b>
          <span className="iii-cloud-desc">{`${c.envName} deploys with what is set`}</span>
        </div>
      ) : null}
      {needsCard}
      {setCard}
      {optionalCard}
      {q && !needs.length && !done.length && !optional.length ? (
        <p className="iii-cloud-desc">{`No name has “${query.trim()}” in it.`}</p>
      ) : null}
    </>
  )

  const names = v?.items.map((i) => i.name) ?? rows.map((r) => r.name)
  const counts = [
    nNeeds ? `${nNeeds} need a value` : null,
    nSet ? `${nSet} set` : null,
    nOptional ? `${nOptional} optional` : null,
  ]
    .filter(Boolean)
    .join(' · ')
  const dbLine = databases.length ? `${databases.map((r) => r.name).join(', ')} (the database it made)` : ''
  const deployLine = builtins.length
    ? `at each deploy ${builtins
        .slice(0, 2)
        .map((r) => r.name)
        .join(', ')}${builtins.length > 2 ? ` and ${builtins.length - 2} more` : ''}`
    : ''
  return (
    <div className="iii-cloud-set" data-narrow={narrow ? '' : undefined}>
      <PlaceTitle
        title="Secrets & variables"
        line={
          v ? (
            <>
              <Mono>{v.manifest}</Mono> {v.items.length ? `reads ${plural(v.items.length, 'name')}` : 'reads no names'}{' '}
              in {c.envName}{' '}
              <OpenInIde
                host={host}
                context={{
                  type: 'file',
                  path: inWorkspace(status, v.manifest, v.read_from === 'checkout' ? status.project?.path : undefined),
                }}
                what={v.manifest}
              />
            </>
          ) : loading ? (
            ''
          ) : (
            `${plural(rows.length, 'name')} in ${c.envName}`
          )
        }
      >
        <span className="iii-cloud-row iii-cloud-set-head">
          <Button size="sm" variant="secondary" disabled={!v || readOnly} onClick={() => setDialog({ paste: true })}>
            Paste a .env
          </Button>
          <Button
            size="sm"
            variant="secondary"
            disabled={readOnly}
            aria-expanded={adding}
            onClick={() => setAdding(!adding)}
          >
            Add a name
          </Button>
        </span>
      </PlaceTitle>
      {v && readOnly ? <ReadOnly host={host} status={status} values={v} /> : null}
      <Restart c={c} vars={vars.data?.variables ?? []} dismissed={dismissed} dismiss={dismiss} ask={setConfirm} />
      <Asked c={c} />
      {values.error
        ? errorNotice(`Couldn't read the names your compose file reads`, plainMessage(values.error), values.refetch)
        : null}
      {adding ? (
        <Panel className="iii-cloud-panel iii-cloud-set-add">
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
        </Panel>
      ) : null}
      {unanswered
        ? errorNotice(
            `Couldn't read ${c.envName}'s secrets and variables from iii cloud`,
            `${plainMessage(vars.error as WorkerError)} The names below are the ones your compose file reads; whether each is set shows once iii cloud answers.`,
            vars.refetch,
          )
        : null}
      {loading && none ? (
        <SectionCard title="Secrets & variables" flush>
          <div className="iii-cloud-set-skels" aria-busy>
            {[0, 1, 2, 3].map((n) => (
              <div key={n} className="iii-cloud-set-srow">
                {[0, 1, 2, 3].map((m) => (
                  <Skeleton key={m} />
                ))}
              </div>
            ))}
          </div>
        </SectionCard>
      ) : unanswered ? (
        names.length ? (
          <SectionCard title="Names your compose file reads" count={names.length}>
            <div className="iii-cloud-set-chips">
              {names.slice(0, 6).map((n) => (
                <Chip key={n} tone="neutral">
                  <Mono>{n}</Mono>
                </Chip>
              ))}
              {names.length > 6 ? <span className="iii-cloud-desc">{`and ${names.length - 6} more`}</span> : null}
            </div>
          </SectionCard>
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
        <>
          {narrow ? null : (
            <div className="iii-cloud-set-bar">
              <SearchField
                className="iii-cloud-set-search"
                value={query}
                onChange={setQuery}
                placeholder="Find a name"
                aria-label="Find a name"
              />
              {counts ? <span className="iii-cloud-desc">{counts}</span> : null}
            </div>
          )}
          {groups}
        </>
      )}
      <p className="iii-cloud-desc" role="status">
        {said}
      </p>
      {databases.length || builtins.length ? (
        <p className="iii-cloud-set-iii">
          <Cloud aria-hidden />
          <span>{`Set by iii cloud, nothing to do: ${[dbLine, deployLine].filter(Boolean).join(' and ')}.`}</span>
        </p>
      ) : null}
      <ConfigHistory host={host} status={status} envId={envId} envName={c.envName} narrow={narrow} go={go} />
      <p className="iii-cloud-desc iii-cloud-set-note">
        Secret values are never shown, here or in iii cloud.
        {reads ? ` A name a worker reads can't be deleted: ${and(reads.required_by)} reads ${reads.name}.` : ''}
      </p>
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
            detail="Not written to .env: the file is tracked by git"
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
