// Worker config (Secrets & variables, third line tab): each worker's config fields from `/config`, where each value
// comes from, edited in place by type. What is typed and not applied waits in a bar at the foot (the console's bar of
// changes not applied): Apply saves it as the draft, then applies the draft as a new version, expecting the version
// that was read (a 409 means the config moved). Secrets never come through here: a credential-shaped field is hidden
// and read-only, and its value is never put in a draft; secrets have `iii-cloud::secret`.

import type { Host } from '@iii-dev/console-ui'
import { Button, ConfirmDialog, Input, Select, ShadcnTextarea } from '@iii-dev/console-ui'
import { Lock } from 'lucide-react'
import { useRef, useState } from 'react'
import { ReadError, SkelRows } from './CloudBits'
import * as cl from './cloud'
import { applyConfig, saveConfigDraft, useConfig } from './cloudData'
import { plainMessage, plural } from './model'
import { ErrorPanel, Mono, Notice, useDraft } from './parts'
import type { ConfigField, ConfigView, Status } from './types'

/** The API's words for where a value comes from (cloud-v1.yaml, ConfigField.source). */
export const SOURCE = {
  default: 'Default',
  manifest: 'Set in worker-compose.yaml (read-only)',
  managed: 'Managed by iii cloud',
  ui: 'Set here',
} as const

/** When a change to a field applies (the console's words): a file's on the next deployment, a managed one's never. */
export function whenApplies({ source, applies }: Pick<ConfigField, 'source' | 'applies'>): string | undefined {
  if (source === 'managed') return undefined
  const groups = applies.startsWith('after_restart:') ? applies.slice('after_restart:'.length).split(',') : []
  return groups.length ? `After restart of ${groups.join(', ')}` : 'On the next deployment'
}

/** What a worker's role chip says, in words (the API's `http`, `resource`, `cron`, `code`). */
const ROLE = {
  code: 'Runs your code',
  http: 'Serves HTTP',
  cron: 'Runs on a schedule',
  resource: 'A resource iii cloud runs',
} as const

type Kind = 'text' | 'number' | 'boolean' | 'list' | 'object'

const kindOf = ({ value, draft }: ConfigField): Kind => {
  const sample = value ?? draft
  if (Array.isArray(sample)) return 'list'
  if (typeof sample === 'number') return 'number'
  if (typeof sample === 'boolean') return 'boolean'
  return sample !== null && typeof sample === 'object' ? 'object' : 'text'
}

/** A value as its field shows it: text as is, nothing for null, a list or an object as indented JSON. */
const show = (v: unknown) =>
  v === null || v === undefined
    ? ''
    : typeof v === 'string'
      ? v
      : JSON.stringify(v, null, typeof v === 'object' ? 2 : undefined)

/** A value in a sentence: JSON, `default` for null. */
const say = (v: unknown) => (v === null || v === undefined ? 'default' : JSON.stringify(v))

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

const TYPES = {
  number: ['a number', 'Write a number, such as 3.'],
  boolean: ['true or false', 'Write true or false.'],
  list: ['a list', 'Write the list as JSON, such as ["https://acme.com"].'],
  object: ['an object', 'Write the object as JSON, such as {"key": "value"}.'],
} as const

type Parsed = { value: unknown } | { message: string; fix: string }

/** What the text of a field means: empty is `null` (back to its source), text is text, the rest is JSON of its type. */
function parse(key: string, kind: Kind, text: string): Parsed {
  if (text === '') return { value: null }
  if (kind === 'text') return { value: text }
  const [is, fix] = TYPES[kind]
  let value: unknown
  try {
    value = JSON.parse(text)
  } catch {
    return { message: `${key} is not valid JSON.`, fix }
  }
  const object = typeof value === 'object' && value !== null && !Array.isArray(value)
  const right = {
    number: typeof value === 'number',
    boolean: typeof value === 'boolean',
    list: Array.isArray(value),
    object,
  }
  return right[kind] ? { value } : { message: `${key} must be ${is}.`, fix }
}

/** A field that holds a credential as a literal (`${VAR}` references are fine): never shown, never edited here. */
const CREDENTIAL = /(secret|passw(or)?d|token|api[_-]?key|private[_-]?key|credential)/i
/** How a credential is written instead: a reference to a variable. */
const REF = ['$', '{VAR}'].join('')
const literal = (key: string, v: unknown) =>
  CREDENTIAL.test(key) && typeof v === 'string' && v !== '' && !v.includes('${')
export const isSecret = (f: ConfigField) => [f.value, f.draft].some((v) => literal(f.key, v))
/** A value in a diff: a credential's literal is never shown (`hidden`). */
export const diffValue = (key: string, v: unknown) => (literal(key, v) ? 'hidden' : v)

/** A field with what the person typed in it, and what that makes of it. */
export type Row = {
  worker: string
  field: ConfigField
  id: string
  secret: boolean
  /** What the input holds: what was typed, else the draft. */
  text: string
  problem?: { message: string; fix: string }
  /** The value once applied: `null` is a reset to the source. */
  next: unknown
  /** It will differ from what is applied. */
  changed: boolean
  /** It will differ from the draft, so the draft is to be written. */
  send: boolean
}

export function rowOf(worker: string, field: ConfigField, edit: string | undefined): Row {
  const secret = isSecret(field)
  const parsed = edit === undefined || secret ? undefined : parse(field.key, kindOf(field), edit)
  // A credential typed as a literal is a problem, never a change: it is not shown in the bar or sent in a draft.
  const credential = !!parsed && 'value' in parsed && literal(field.key, parsed.value)
  const problem =
    parsed && 'message' in parsed
      ? parsed
      : credential
        ? {
            message: `${field.key} holds a credential.`,
            fix: `Write it as ${REF}; the value goes in Secrets & variables.`,
          }
        : undefined
  const typed = parsed && 'value' in parsed && !credential ? parsed : undefined
  const reset = typed?.value === null
  const next = typed ? typed.value : field.draft
  const set = field.source === 'ui'
  const live = field.editable && !secret
  return {
    worker,
    field,
    id: `wc-${worker}-${field.key}`.replace(/[^\w-]/g, '_'),
    secret,
    text: edit ?? show(field.draft),
    problem,
    next,
    changed: live && (reset ? set : !same(next, field.value)),
    send: live && typed !== undefined && (reset ? set : !same(next, field.draft)),
  }
}

/** A field whose draft differs from what is applied; a credential's literal in the draft counts, so Discard clears it. */
const staged = (f: ConfigField) => f.editable && !same(f.draft, f.value)

export type WorkerConfigState = ReturnType<typeof useWorkerConfig>

/**
 * Everything the tab and the screen around it need: the read, what is typed (kept while another tab is open), the
 * rows, the count of changes not applied, and the writes. `onWrote` runs after a write landed (re-read the versions).
 */
export function useWorkerConfig(host: Host, status: Status, envId: string, onWrote: () => void) {
  const config = useConfig(host, status, envId)
  const [edits, setEdits] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState(false)
  const [asking, setAsking] = useState(false)
  const [moved, setMoved] = useState(false)
  const [notice, setNotice] = useState('')
  const [error, setError] = useState<Error | null>(null)
  const [pressed, setPressed] = useState(false)
  // One idempotency key per confirmation: a retry after a timeout does it once.
  const attempt = useRef<string>('')

  const view = config.data
  const workers = (view?.workers ?? []).filter((w) => w.fields.length > 0)
  const rows = workers.flatMap((w) => w.fields.map((f) => rowOf(w.name, f, edits[`${w.name} ${f.key}`])))
  const changes = rows.filter((r) => r.changed)
  const problems = rows.filter((r) => r.problem)
  const version = view?.version ?? 0
  // A typed value nobody applied keeps the route: leaving asks first.
  useDraft(changes.length + problems.length > 0)

  const done = (message: string, clear?: string[]) => {
    setEdits((all) => (clear ? Object.fromEntries(Object.entries(all).filter(([k]) => !clear.includes(k))) : {}))
    setNotice(message)
    config.refetch()
    onWrote()
  }
  const body = () => {
    const out: Record<string, Record<string, unknown>> = {}
    for (const r of rows.filter((r) => r.send)) out[r.worker] = { ...out[r.worker], [r.field.key]: r.next }
    return out
  }
  /** Apply: the typed fields become the draft, then the draft a new version, if the config is still at `version`. */
  const apply = async () => {
    const key = attempt.current || crypto.randomUUID()
    attempt.current = key
    setBusy(true)
    setError(null)
    try {
      const draft = body()
      if (Object.keys(draft).length) await saveConfigDraft(host, status, envId, draft, `${key}:draft`)
      const made = await applyConfig(host, status, envId, version, `${key}:apply`)
      attempt.current = ''
      setAsking(false)
      done(`Applied as v${made.number}. It applies on the next deployment.`)
    } catch (err) {
      const answered = (err as { status?: number }).status
      // An answered refusal ends this ask: the next click is a new one (the same key with another body is a 422).
      if (typeof answered === 'number' && answered >= 400 && answered < 500) attempt.current = ''
      if (answered === 409) {
        // Someone applied after this was read: nothing was applied; read it again before choosing.
        setAsking(false)
        setMoved(true)
      } else throw err
    } finally {
      setBusy(false)
    }
  }
  /** A write that is not Apply: one at a time, its refusal said on the tab. */
  const run = async (job: () => Promise<string>, clear?: string[]) => {
    setBusy(true)
    setError(null)
    setNotice('')
    try {
      done(await job(), clear)
    } catch (err) {
      setError(err as Error)
      // Discard is two writes: a failure between them leaves the shared draft half-reset, so read it again.
      config.refetch()
    } finally {
      setBusy(false)
    }
  }
  const reset = (r: Row) =>
    run(async () => {
      await saveConfigDraft(host, status, envId, { [r.worker]: { [r.field.key]: null } })
      return `Reset ${r.field.key} to its default. Apply as v${version + 1} to make it a version.`
    }, [`${r.worker} ${r.field.key}`])
  /** Discard puts the draft back on what is applied (`null` returns a field to its source, the rest get their value). */
  const discard = () =>
    run(async () => {
      const by = (v: ConfigView, value: (f: ConfigField) => unknown) => {
        const out: Record<string, Record<string, unknown>> = {}
        for (const w of v.workers)
          for (const f of w.fields.filter(staged)) {
            const next = value(f)
            if (next !== undefined) out[w.name] = { ...out[w.name], [f.key]: next }
          }
        return out
      }
      const nulls = view ? by(view, () => null) : {}
      if (Object.keys(nulls).length) {
        const after = await saveConfigDraft(host, status, envId, nulls)
        // An applied credential literal is never sent back: its draft stays reset.
        const left = by(after, (f) => (isSecret(f) ? undefined : f.value))
        if (Object.keys(left).length) await saveConfigDraft(host, status, envId, left)
      }
      return 'Discarded the changes not applied.'
    })

  return {
    config,
    view,
    workers,
    rows,
    changes,
    problems,
    version,
    edits,
    setEdits,
    busy,
    asking,
    setAsking,
    moved,
    setMoved,
    notice,
    error,
    pressed,
    setPressed,
    apply,
    reset,
    discard,
    /** What the tab wears: how many fields wait to be applied. */
    unapplied: changes.length,
    fields: rows.length,
  }
}

/** The bar's and the dialog's lines: `worker.key  old → new`, and when it applies. */
const lineOf = (r: Row) => `${r.worker}.${r.field.key} ${say(r.field.value)} → ${say(r.next)}`

function FieldRow({ wc, row, narrow }: { wc: WorkerConfigState; row: Row; narrow: boolean }) {
  const { field, id, text, problem, changed, secret } = row
  const kind = kindOf(field)
  const readOnly = !field.editable || secret
  const when = secret ? undefined : whenApplies(field)
  const type = (v: string) => {
    wc.setPressed(false)
    wc.setEdits({ ...wc.edits, [`${row.worker} ${field.key}`]: v })
  }
  const describe = [`${id}-src`, problem && `${id}-err`, changed && `${id}-was`].filter(Boolean).join(' ')
  const control = secret ? (
    <span className="iii-cloud-wc-hidden">
      <Lock aria-hidden />
      Hidden. A credential is set as a secret, never here.
    </span>
  ) : readOnly ? (
    <pre className="iii-cloud-wc-value iii-cloud-mono" id={id}>
      {show(field.draft) || 'Default'}
    </pre>
  ) : kind === 'boolean' ? (
    <Select
      id={id}
      aria-label={field.key}
      value={text}
      options={[
        { value: '', label: 'Default' },
        { value: 'true', label: 'true' },
        { value: 'false', label: 'false' },
      ]}
      onChange={type}
    />
  ) : kind === 'list' || kind === 'object' || text.includes('\n') ? (
    <ShadcnTextarea
      id={id}
      className="iii-cloud-wc-area"
      value={text}
      rows={Math.min(10, Math.max(3, text.split('\n').length))}
      spellCheck={false}
      autoComplete="off"
      aria-invalid={problem ? true : undefined}
      aria-describedby={describe}
      onChange={(e) => type(e.target.value)}
    />
  ) : (
    <Input
      id={id}
      value={text}
      placeholder={field.value === null ? 'Default: none' : 'Default'}
      inputMode={kind === 'number' ? 'decimal' : undefined}
      spellCheck={false}
      autoComplete="off"
      aria-invalid={problem ? true : undefined}
      aria-describedby={describe}
      onChange={type}
    />
  )
  return (
    <div className="iii-cloud-wc-row" data-changed={changed || undefined} data-readonly={readOnly || undefined}>
      <div className="iii-cloud-wc-key">
        <label htmlFor={id} className="iii-cloud-mono">
          {field.key}
        </label>
        {field.editable && (field.source === 'ui' || secret) ? (
          <Button
            variant="ghost"
            size="sm"
            aria-label={`Reset ${field.key}`}
            disabled={wc.busy}
            onClick={() => void wc.reset(row)}
          >
            Reset
          </Button>
        ) : null}
      </div>
      <div className="iii-cloud-wc-val">
        {control}
        {problem ? (
          <p className="iii-cloud-wc-err" id={`${id}-err`}>
            {problem.message} {problem.fix}
          </p>
        ) : null}
        {changed ? (
          <p className="iii-cloud-desc" id={`${id}-was`}>
            Applied now: <Mono>{say(field.value)}</Mono>
          </p>
        ) : null}
        {!narrow && !secret && !field.editable && field.source === 'manifest' ? (
          <p className="iii-cloud-desc">
            Change it in <Mono>worker-compose.yaml</Mono> and push.
          </p>
        ) : null}
      </div>
      <div className="iii-cloud-wc-meta">
        <cl.Chip>
          {!field.editable || secret ? <Lock aria-hidden /> : null}
          <span id={`${id}-src`}>{SOURCE[field.source]}</span>
        </cl.Chip>
        {when ? <span className="iii-cloud-desc">{when}</span> : null}
        {changed ? <cl.Stamp tone="warn">Not applied</cl.Stamp> : null}
      </div>
    </div>
  )
}

/** The bar of changes not applied, at the foot of this tab only (Names has its own). */
function Bar({ wc, narrow }: { wc: WorkerConfigState; narrow: boolean }) {
  const [reviewing, setReviewing] = useState(false)
  const n = wc.changes.length
  const fixing = wc.problems.length
  if (n + fixing === 0) return null
  const detail = wc.changes.map(lineOf).join(' · ')
  return (
    <section className="iii-cloud-wc-bar" aria-label="Changes not applied" data-narrow={narrow || undefined}>
      {reviewing && n > 0 ? (
        // biome-ignore lint/a11y/useSemanticElements: a named group of read-only lines, not a form's fieldset
        <div className="iii-cloud-wc-diff" id="wc-diff" role="group" aria-label="What Apply changes">
          {wc.changes.map((r) => (
            <div key={r.id} className="iii-cloud-wc-dline">
              <cl.Chip>{r.worker}</cl.Chip>
              <Mono>{r.field.key}</Mono>
              <Mono>
                {say(r.field.value)} → {say(r.next)}
              </Mono>
              <span className="iii-cloud-desc">{whenApplies(r.field)}</span>
            </div>
          ))}
        </div>
      ) : null}
      <div className="iii-cloud-wc-barline">
        <cl.Dot tone="warn" />
        <b>{n > 0 ? `${plural(n, 'change')} not applied` : `${plural(fixing, 'field')} to fix`}</b>
        {n > 0 && !narrow ? (
          <span className="iii-cloud-wc-detail iii-cloud-mono" title={detail}>
            {detail}
          </span>
        ) : null}
        {fixing > 0 && n > 0 ? <span className="iii-cloud-wc-err">{plural(fixing, 'field')} to fix first.</span> : null}
        <span className="iii-cloud-wc-actions">
          {n > 0 ? (
            <Button
              variant="secondary"
              aria-expanded={reviewing}
              aria-controls="wc-diff"
              onClick={() => setReviewing(!reviewing)}
            >
              {reviewing ? 'Hide diff' : 'Review diff'}
            </Button>
          ) : null}
          <Button variant="ghost" disabled={wc.busy} onClick={() => void wc.discard()}>
            Discard
          </Button>
          <Button
            variant="primary"
            disabled={wc.busy}
            onClick={() => {
              wc.setPressed(true)
              if (fixing === 0) wc.setAsking(true)
            }}
          >
            {`Apply as v${wc.version + 1}`}
          </Button>
        </span>
      </div>
      {wc.pressed && fixing > 0 ? (
        <p className="iii-cloud-wc-err">{`${wc.problems[0]?.problem?.message} ${wc.problems[0]?.problem?.fix}`}</p>
      ) : null}
    </section>
  )
}

export function WorkerConfig({ wc, envName, narrow }: { wc: WorkerConfigState; envName: string; narrow: boolean }) {
  const { config, view } = wc
  const n = wc.changes.length
  return (
    <div className="iii-cloud-wc" data-narrow={narrow || undefined}>
      {wc.moved ? (
        <Notice
          variant="warn"
          headline="The config moved while you were editing"
          detail="Someone applied a new version, so nothing was applied. Your typed values stay here; read it again to see what changed."
          action={
            <button
              type="button"
              className="iii-cloud-linkbtn"
              onClick={() => {
                wc.setMoved(false)
                config.refetch()
              }}
            >
              Read it again
            </button>
          }
        />
      ) : null}
      {config.error ? (
        <ReadError
          headline={`Couldn't read ${envName}'s worker config from iii cloud`}
          detail={plainMessage(config.error)}
          retry={config.refetch}
        />
      ) : !view ? (
        <cl.Panel title="Worker config" role="region" aria-label="Worker config" flush>
          <SkelRows rows={3} />
        </cl.Panel>
      ) : wc.workers.length === 0 ? (
        <p className="iii-cloud-desc">No worker of {envName} has config fields yet.</p>
      ) : (
        <>
          <p className="iii-cloud-desc">
            {plural(wc.fields, 'field')} in {plural(wc.workers.length, 'worker')} ·{' '}
            {view.version === 0 ? 'no version applied yet' : `showing v${view.version}`}. Write credentials as{' '}
            <Mono>
              {'$'}
              {'{VAR}'}
            </Mono>
            , never as literals. The draft is shared with everyone who edits {envName}.
          </p>
          {wc.workers.map((w) => (
            <cl.Panel
              key={w.name}
              title={w.name}
              count={w.fields.length}
              role="region"
              aria-label={`${w.name} config`}
              end={w.role ? <cl.Chip>{ROLE[w.role]}</cl.Chip> : undefined}
              flush
            >
              <div className="iii-cloud-wc-rows">
                {wc.rows
                  .filter((r) => r.worker === w.name)
                  .map((r) => (
                    <FieldRow key={r.field.key} wc={wc} row={r} narrow={narrow} />
                  ))}
              </div>
            </cl.Panel>
          ))}
        </>
      )}
      <p className="iii-cloud-desc" role="status">
        {wc.notice}
      </p>
      {wc.error ? <ErrorPanel error={{ code: 'CONFIG', message: wc.error.message }} /> : null}
      <Bar wc={wc} narrow={narrow} />
      <ConfirmDialog
        open={wc.asking}
        onOpenChange={(o) => wc.setAsking(o)}
        title={`Apply config v${wc.version + 1} to ${envName}`}
        description={
          <>
            {plural(n, 'change')} on top of {wc.version === 0 ? 'the package defaults' : `v${wc.version}`}:{' '}
            {wc.changes.map(lineOf).join(' · ')}. It applies on the next deployment.
          </>
        }
        confirmLabel={`Apply as v${wc.version + 1}`}
        busyLabel="Applying…"
        onConfirm={wc.apply}
      />
    </div>
  )
}
