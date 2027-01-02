// The secrets and variables the compose file reads, in a dialog (the check's and the secrets place's): the names that need a value, then the optional ones, where each value comes from,
// one Save through `iii-cloud::values::save`. Typed and pasted values live in this component's state only: never
// in pane state, the route, storage or a log. A row's value clears once it is saved, and all of them on unmount.

import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  Chip,
  ConfirmDialog,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Eyebrow,
  IconButton,
  Input,
  SegmentedControl,
  Select,
  ShadcnTextarea,
} from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { ChevronDown, ChevronUp, CircleAlert, ClipboardPaste, X } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useId, useRef, useState } from 'react'
import { ConnectView } from './ConnectView'
import * as cl from './cloud'
import { preselected } from './findings'
import { useActions } from './hub'
import {
  envPageUrl,
  needsConnect,
  plainMessage,
  plural,
  signInRequired,
  tilde,
  valueMessage,
  when,
  workerError,
} from './model'
import { Dot, ErrorPanel, Mono, Notice, Spinner, useDraft } from './parts'
import { keepLineBreaks } from './SecretEntry'
import type { SaveItem, Status, ValueItem, Values, ValuesSaved, WorkerError } from './types'

/**
 * The lines of a .env file, as iii cloud's console reads them (`env-import.tsx`): `NAME=value`, `export NAME=value`,
 * a value in single or double quotes up to the first closing one, across lines when it has a line break (a PEM)
 * (inside double quotes `\"` doesn't close it, and reads as a quote, `\n` as a new line), a `#` comment on its own
 * line or after a value. A quote never closed by the end of the text gives `unread: true` and no value: never a
 * truncated one. The last line of a name wins.
 */
// iii cloud's variable names (the same rule as the Add form): anything else is not a name, so never listed.
export const isVariableName = (name: string) => /^[A-Z_][A-Z0-9_]*$/.test(name) && name.length <= 128
// A later `NAME=value` line is a new entry, never the closing line of an earlier value (`==` is base64 padding).
const ASSIGNMENT = /^\s*(?:export\s+)?[A-Z_][A-Z0-9_]*\s*=(?!=)/
export function parseEnv(text: string): { name: string; value: string; unread?: boolean }[] {
  const found = new Map<string, { value: string; unread?: boolean }>()
  const lines = text.split(/\r?\n/)
  for (let n = 0; n < lines.length; n++) {
    const line = lines[n].trim()
    if (!line || line.startsWith('#')) continue
    const match = /^(?:export\s+)?([^=\s]+)\s*=\s*(.*)$/.exec(line)
    if (!match) continue
    const [, name, rest] = match
    let value = rest
    const quote = value[0]
    const closing = (v: string) => {
      if (quote === "'") return v.indexOf("'", 1)
      for (let i = 1; i < v.length; i++) {
        if (v[i] === '\\') i++
        else if (v[i] === '"') return i
      }
      return -1
    }
    let end = quote === "'" || quote === '"' ? closing(value) : -1
    // A quote still open: read on to the line that closes it, only when nothing but a comment follows the quote
    // there. Otherwise the name is unread and parsing resumes at the line after the opening one.
    const open = n
    while ((quote === "'" || quote === '"') && end < 0 && n + 1 < lines.length && !ASSIGNMENT.test(lines[n + 1])) {
      value += `\n${lines[++n]}`
      end = closing(value)
    }
    if (end > 0 && n > open && !/^\s*(#.*)?$/.test(value.slice(end + 1).split('\n')[0] ?? '')) {
      end = -1
    }
    if (end < 0) n = open
    found.delete(name)
    if ((quote === "'" || quote === '"') && end < 0) {
      found.set(name, { value: '', unread: true })
      continue
    }
    if (end > 0) {
      value = value.slice(1, end)
      if (quote === '"') value = value.replaceAll('\\n', '\n').replaceAll('\\"', '"')
    } else {
      value = value.replace(/\s+#.*$/, '').trim()
    }
    found.set(name, { value })
  }
  return [...found].map(([name, x]) => ({ name, ...x }))
}

/** A name with no value in iii cloud the person is asked about (a default in the file is not asked). */
/** The local run has no value for it (`LOCAL_VARIABLE_UNSET`); never the database, the local run makes its own Postgres. */
export const unsetHere = (i: ValueItem) => i.here === 'unset' && !i.database
/** Set in iii cloud, but the run on this machine has no value: only this machine can fix it (an env file, or a skip). Never written to iii cloud from here. */
export const missingHere = (i: ValueItem) => i.in_cloud === 'set' && unsetHere(i)
/** The env files the run reads next to the compose file or in the folder, for an environment: `.env.<name>` first. */
export const runFiles = (env: string) => [
  ...new Set([
    ...(/^[a-z0-9-]+$/.test(env) && env !== 'example' ? [`.env.${env}`] : []),
    '.env.production',
    '.env.local',
    '.env',
  ]),
]

export type ValuesRead = { data: Values | null; error: WorkerError | null; loading: boolean; refetch: () => void }
type Ask = { manifest?: string | null; from?: 'workspace' | 'checkout' }

/**
 * `iii-cloud::values` for one compose file in the selected environment, read again when the file or the environment
 * changes, when a check finishes and on `refetch`. `ask` null reads nothing. An answer to an older request, or for
 * an environment that is no longer the selected one, is dropped: another environment's values never show. Until
 * `refetch` it is the page that reads, not the person: 1Password is not asked for a value then. `pressed`: it is the person.
 */
export function useValues(host: Host, status: Status, ask: Ask | null, pressed = false): ValuesRead {
  const env = status.project?.environment?.id ?? ''
  const key = ask ? JSON.stringify([ask.manifest ?? null, ask.from ?? null, env]) : null
  const [state, setState] = useState<{ key: string | null; data: Values | null; error: WorkerError | null }>({
    key: null,
    data: null,
    error: null,
  })
  const [busy, setBusy] = useState(false)
  const [tick, setTick] = useState(0)
  const unasked = !pressed && tick === 0
  const seq = useRef(0)
  const refetch = useCallback(() => setTick((t) => t + 1), [])
  const check = status.check ? `${status.check.id}:${status.check.run?.status ?? ''}` : ''
  useEffect(() => {
    if (key === null) return
    const mine = ++seq.current
    const [manifest, from, selected] = JSON.parse(key) as [string | null, string | null, string]
    setBusy(true)
    host.iii
      .call<Values>(
        'iii-cloud::values',
        { ...(manifest ? { manifest } : {}), ...(from ? { from } : {}), ...(unasked ? { unasked } : {}) },
        {
          timeoutMs: 60_000,
        },
      )
      .then(
        (out) => {
          if (mine !== seq.current) return
          const ours = Array.isArray(out?.items) && (!selected || out.environment_id === selected)
          setState({ key, data: ours ? out : null, error: null })
          setBusy(false)
        },
        (err) => {
          if (mine !== seq.current) return
          setState((s) => ({ ...s, key, error: workerError(err, errorCode(err), errorMessage(err)) }))
          setBusy(false)
        },
      )
  }, [host, key, check, tick, unasked])
  const fresh = state.key === key
  return {
    data: fresh ? state.data : null,
    error: fresh ? state.error : null,
    loading: key !== null && (!fresh || busy),
    refetch,
  }
}

type Kind = 'secret' | 'variable'
/** Where a row's value comes from: `env_file:<file>`, `copy:<environment id>` or one of the plain ones. */
type Source = string
type Pick = { source: Source; value?: string; multi?: boolean }
/** `note`: a saved value the local run's .env didn't get (LOCAL_NOT_SAVED); `file`: the source it failed with. */
type RowState =
  | { s: 'saving' }
  | { s: 'saved'; note?: WorkerError }
  | { s: 'error'; error?: WorkerError; file?: string }

export type ValuesEditorProps = {
  host: Host
  status: Status
  /** The compose file; none: the latest check's, else the environment's. */
  manifest?: string | null
  /** `checkout`: the compose file of the person's folder (Deploy step 1); default the agent's copy. */
  from?: 'workspace' | 'checkout'
  narrow: boolean
  /** After a save where every value was written. */
  onSaved?: (results: ValuesSaved['results']) => void
  /** "Cancel" and the close button. */
  onClose?: () => void
  /** What follows a save, said on its button ("and check again"). */
  after?: string
  /** Buttons off (a check is running). */
  disabled?: boolean
  /** A read the caller already holds. */
  read?: ValuesRead
  /** Only these names (the check's "values the local run needs"); every name the file reads when none of them is listed. */
  only?: string[]
  /** Told when a row or the pasted text holds something typed that is not saved (the dialog asks before it closes). */
  onDraft?: (has: boolean) => void
  /** Open on the Paste a .env step. */
  paste?: boolean
  /** After any save that reached the worker, even a partly refused one: something may have changed in iii cloud. */
  onAttempt?: () => void
}

/** A name that wraps only after its underscores (`HARNESS_E2E_` / `OIDC_AUDIENCE`), never inside a word. */
const breakable = (name: string) => name.split(/(?<=_)/).flatMap((part, n) => (n ? [<wbr key={n} />, part] : [part]))

/** What stops a deploy or the run here: a required name, one the agent asked for, one the run here lacks. */
const must = (i: ValueItem) => i.need === 'required' || !!i.asked || unsetHere(i)

/** The row's choice before the person makes one: Keep a set name, else the first preselected source. */
function initial(i: ValueItem): Pick {
  if (missingHere(i)) return { source: 'none' }
  if (i.in_cloud === 'set' && !unsetHere(i)) return { source: 'keep' }
  if (i.invalid_name) return { source: 'none' }
  const s = preselected(i)[0]
  if (s?.source === 'env_file') return { source: `env_file:${s.file}` }
  if (s?.source === 'env_url') return { source: 'env_url' }
  return { source: 'typed', value: '' }
}

function options(i: ValueItem): { value: string; label: string }[] {
  // iii cloud already has it: only this machine can fix it.
  if (missingHere(i)) return []
  const out: { value: string; label: string }[] = []
  if (i.in_cloud === 'set') out.push({ value: 'keep', label: 'Keep' })
  out.push({ value: 'typed', label: i.in_cloud === 'set' ? 'Replace' : 'Type a value' })
  for (const s of i.suggestions) {
    if (s.source === 'env_file')
      out.push({ value: `env_file:${s.file}`, label: `From ${s.file}${s.local ? ' (points at localhost)' : ''}` })
    else if (s.source === 'env_url') out.push({ value: 'env_url', label: "This environment's address" })
    else out.push({ value: `copy:${s.environment_id}`, label: `Copy from ${s.environment}` })
  }
  // The worker accepts it for any name; a name with a default keeps its default.
  if (i.need !== 'has_default') out.push({ value: 'leave_empty', label: 'Leave empty' })
  return out
}

const fileOf = (p: Pick) => (p.source.startsWith('env_file:') ? p.source.slice('env_file:'.length) : undefined)

/** The names a compose file reads that need a value, then the optional ones, and one Save for the values chosen. */
export function ValuesEditor(props: ValuesEditorProps) {
  const own = useValues(
    props.host,
    props.status,
    props.read ? null : { manifest: props.manifest, from: props.from },
    true,
  )
  const read = props.read ?? own
  // The page's own read left them closed: the person opened the values now.
  const closed = !!read.data?.unopened?.length
  const { refetch } = read
  useEffect(() => {
    if (closed) refetch()
  }, [closed, refetch])
  // Choices belong to one environment: another one starts with none, so a typed value never follows a switch.
  return <Editor key={read.data?.environment_id ?? ''} {...props} read={read} />
}

function Editor(props: ValuesEditorProps & { read: ValuesRead }) {
  const { host, status, narrow, read } = props
  const v = read.data
  const { busy, error, call } = useActions(host)
  const [picks, setPicks] = useState<Record<string, Pick>>({})
  const [kinds, setKinds] = useState<Record<string, Kind>>({})
  const [rows, setRows] = useState<Record<string, RowState>>({})
  // The Paste a .env step: the text stays when the person goes Back.
  const [pasting, setPasting] = useState(!!props.paste)
  const [text, setText] = useState('')
  // What the last save did, in one line ("1 saved, 2 not saved").
  const [tally, setTally] = useState<{ ok: number; failed: number } | null>(null)
  // Optional: folded until it holds a chosen value (or the person opens it); every optional name behind "Show them".
  const [fold, setFold] = useState<boolean | null>(null)
  const [every, setEvery] = useState(false)
  const pasteId = useId()

  const env = v?.environment ?? status.project?.environment?.name ?? 'this environment'
  const all = v?.items ?? []
  const some = props.only ? all.filter((i) => props.only?.includes(i.name)) : []
  // With `only` given, names that left the read leave nothing to set: never the full list. The database is iii cloud's.
  const items = (props.only ? some : all).filter((i) => !i.database || i.asked)
  const readOnly = !!v && v.save !== 'ok'
  // The copy the local run reads its .env from: where a saved value also lands (DJ-09).
  const copy = status.project?.workspace?.mode === 'worktree' ? status.project.workspace.path : null
  const saved = (i: ValueItem) => rows[i.name]?.s === 'saved'
  const pickOf = (i: ValueItem): Pick => picks[i.name] ?? (saved(i) ? { source: 'keep' } : initial(i))
  const kindOf = (i: ValueItem): Kind => kinds[i.name] ?? i.type
  const toSave = (i: ValueItem): SaveItem | null => {
    // iii cloud already has it: nothing about it is ever sent to `values::save` from here.
    if (missingHere(i)) return null
    const p = pickOf(i)
    const file = fileOf(p)
    if (p.source === 'typed') return p.value ? { name: i.name, from: 'typed', type: kindOf(i), value: p.value } : null
    if (p.source === 'env_url') return { name: i.name, from: 'env_url' }
    if (p.source === 'leave_empty') return { name: i.name, from: 'leave_empty' }
    if (file) return { name: i.name, from: 'env_file', type: kindOf(i), file }
    if (p.source.startsWith('copy:')) return { name: i.name, from: 'copy', environment_id: p.source.slice(5) }
    return null
  }
  // A name the file no longer reads is never saved: only the listed rows count.
  const chosen = readOnly ? [] : items.flatMap((i) => toSave(i) ?? [])
  const n = chosen.length

  // A value the agent filled in test mode is not a real one until the person saves their own.
  const filled = (i: ValueItem) => !!i.filled_by_agent && !saved(i)
  const needed = items.filter((i) => filled(i) || (must(i) && (i.in_cloud !== 'set' || unsetHere(i) || saved(i))))
  const others = items.filter((i) => !needed.includes(i) && (i.in_cloud !== 'set' || picks[i.name] || rows[i.name]))
  // A row the person has chosen on stays, even before it holds a value ("Type a value" on a preselected one).
  const touched = (i: ValueItem) => !!toSave(i) || !!rows[i.name] || !!picks[i.name]
  const nNeeded = needed.filter((i) => !!toSave(i)).length
  const nOptional = n - nNeeded
  // What a save would overwrite: names already set in iii cloud that now have a value chosen.
  const nReplace = items.filter((i) => i.in_cloud === 'set' && !!toSave(i)).length
  const open = fold ?? others.some(touched)
  const listed = every ? others : others.filter(touched)

  const set = (name: string, p: Pick) => setPicks((x) => ({ ...x, [name]: p }))

  const save = async () => {
    if (!v || !n) return
    setTally(null)
    const names = chosen.map((x) => x.name)
    const files = new Map(chosen.flatMap((x) => (x.from === 'env_file' ? [[x.name, x.file] as const] : [])))
    setRows((r) => ({ ...r, ...Object.fromEntries(names.map((name) => [name, { s: 'saving' as const }])) }))
    const out = await call<ValuesSaved>('save', 'iii-cloud::values::save', {
      environment_id: v.environment_id,
      manifest: v.manifest,
      items: chosen,
    })
    if (out === null) {
      // The whole call was refused (the error says why): every choice stays for the next Save.
      setRows((r) => Object.fromEntries(Object.entries(r).filter(([name]) => !names.includes(name))))
      return
    }
    const results = out.results ?? []
    const ok = new Set(results.filter((x) => x.ok).map((x) => x.name))
    setRows((r) => {
      const next = { ...r }
      for (const x of results)
        next[x.name] = x.ok ? { s: 'saved', note: x.error } : { s: 'error', error: x.error, file: files.get(x.name) }
      return next
    })
    setPicks((p) => Object.fromEntries(Object.entries(p).filter(([name]) => !ok.has(name))))
    const failed = results.filter((x) => !x.ok)
    setTally({ ok: results.length - failed.length, failed: failed.length })
    // A refused row in the folded group is opened, so it is seen.
    if (failed.some((x) => !needed.some((i) => i.name === x.name))) setFold(true)
    props.onAttempt?.()
    read.refetch()
    if (results.length > 0 && results.every((x) => x.ok)) props.onSaved?.(results)
  }

  // What the pasted text gives: the names the file reads (kept), the ones it does not (left out), unclosed quotes.
  const found = pasting ? parseEnv(text) : []
  const listedNames = new Map(items.map((i) => [i.name, i]))
  // A name that cannot be saved from here (the run lacks it, or iii cloud can't store it) is left out, with why.
  const cannot = (i: ValueItem | undefined) =>
    i?.invalid_name ?? (i && missingHere(i) ? 'set in iii cloud, missing on this machine' : undefined)
  // An empty value is left out: it would turn a set name into an empty Replace.
  const kept = found.filter(
    (e) => !e.unread && e.value !== '' && listedNames.has(e.name) && !cannot(listedNames.get(e.name)),
  )
  const unread = found.filter((e) => e.unread && isVariableName(e.name)).map((e) => e.name)
  // Everything else is listed with why: not read by the file, not a name iii cloud takes, empty, or not savable here.
  const why = (e: { name: string; value: string }) =>
    !isVariableName(e.name)
      ? 'not a name iii cloud takes (capital letters, digits, _)'
      : !listedNames.has(e.name)
        ? 'not read by the compose file'
        : cannot(listedNames.get(e.name))
          ? cannot(listedNames.get(e.name))
          : e.value === ''
            ? 'empty, so left as it is'
            : undefined
  // While a quote stays open, the lines after it are the rest of a value (a key body): never listed as names.
  const open_quote = found.some((e) => e.unread)
  const left = found
    .filter((e) => !e.unread && !kept.includes(e) && (isVariableName(e.name) || !open_quote))
    .map((e) => ({ name: e.name, note: why(e) }))
  const replaces = (name: string) => (listedNames.get(name)?.in_cloud === 'set' ? listedNames.get(name) : undefined)
  const apply = () => {
    // Open the group that holds a pasted name, so every replacement is seen before Save.
    if (kept.some((e) => !needed.includes(listedNames.get(e.name) as ValueItem))) setFold(true)
    setPicks((p) => ({
      ...p,
      ...Object.fromEntries(kept.map((e) => [e.name, { source: 'typed', value: e.value, multi: /\n/.test(e.value) }])),
    }))
    setText('')
    setPasting(false)
  }

  const drafted = !!text.trim() || Object.values(picks).some((p) => p.source === 'typed' && !!p.value)
  useDraft(drafted)
  const onDraft = props.onDraft
  useEffect(() => {
    onDraft?.(drafted)
    return () => onDraft?.(false)
  }, [drafted, onDraft])
  const saving = busy === 'save'
  const off = !!props.disabled || saving
  const count = [nNeeded ? `${nNeeded} needed` : null, nOptional ? `${nOptional} optional` : null]
    .filter(Boolean)
    .join(' and ')
  const sum = readOnly
    ? v?.save === 'role'
      ? 'Ask an Owner or Admin.'
      : null
    : `${n ? `${count} ${n === 1 ? 'value' : 'values'}` : 'Nothing chosen yet'}${nReplace ? ` · replaces ${nReplace} already set` : ''} · nothing is written until you save`

  const row = (i: ValueItem) => (
    <ValueRow
      key={i.name}
      item={i}
      env={env}
      pick={pickOf(i)}
      kind={kindOf(i)}
      state={rows[i.name]}
      onPick={(p) => set(i.name, p)}
      onKind={(k) => setKinds((x) => ({ ...x, [i.name]: k }))}
    />
  )
  const group = (title: string, count: number, note: string, end?: ReactNode) => (
    <div className="iii-cloud-val-ghead">
      <h3>
        <Eyebrow>{title}</Eyebrow>
      </h3>
      <span className="iii-cloud-count">{count}</span>
      <span className="iii-cloud-val-gnote">{note}</span>
      {end}
    </div>
  )
  const chips = (xs: { name: string; note?: string }[], dot?: boolean) => (
    <span className="iii-cloud-val-chips">
      {xs.map((x) => (
        <Chip key={x.name} tone="neutral" title={x.note}>
          {dot ? <Dot tone="ok" /> : null}
          <Mono>{x.name}</Mono>
          {x.note ? <span className="iii-cloud-faint">{x.note}</span> : null}
        </Chip>
      ))}
    </span>
  )

  return (
    <div className="iii-cloud-val" data-narrow={narrow ? '' : undefined}>
      <div className="iii-cloud-val-dhead">
        <div className="iii-cloud-val-dtext">
          <DialogTitle>
            {pasting ? 'Paste a .env' : narrow ? `Values for ${env}` : `Secrets & variables for ${env}`}
          </DialogTitle>
          {v ? (
            <DialogDescription>
              {pasting ? (
                'Paste the lines; the page keeps the names your compose file reads.'
              ) : needed.length ? (
                narrow ? (
                  `The check needs ${needed.length} of ${all.length}`
                ) : (
                  <>
                    The check needs {needed.length} of the {all.length} names <Mono>{v.manifest}</Mono> reads. The other{' '}
                    {all.length - needed.length} are set or optional.
                  </>
                )
              ) : props.only && !some.length ? (
                'Nothing left to set here.'
              ) : (
                <>
                  <Mono>{v.manifest}</Mono> reads {plural(all.length, 'name')}; none needs a value.
                </>
              )}
            </DialogDescription>
          ) : null}
          {v && !readOnly && !pasting && copy ? (
            <p className="iii-cloud-psmall">
              {`A value you save also goes to the .env of your agent's copy, ${tilde(copy)}, for the local run.`}
            </p>
          ) : null}
        </div>
        {v && !readOnly && !pasting ? (
          <Button
            size="sm"
            variant={narrow ? 'ghost' : 'secondary'}
            className="iii-cloud-val-paste-btn"
            onClick={() => setPasting(true)}
          >
            {narrow ? null : <ClipboardPaste aria-hidden />}
            {narrow ? 'Paste .env' : 'Paste a .env'}
          </Button>
        ) : null}
        <IconButton label="Close" variant="ghost" onClick={props.onClose}>
          <X />
        </IconButton>
      </div>
      <div className="iii-cloud-val-body">
        {read.error ? (
          <cl.ReadError
            headline="Couldn't read the names your compose file reads"
            detail={plainMessage(read.error)}
            retry={read.refetch}
          />
        ) : !v ? (
          read.loading ? (
            <cl.SkelRows rows={3} />
          ) : null
        ) : pasting ? (
          <div className="iii-cloud-val-paste">
            <ShadcnTextarea
              id={pasteId}
              aria-label="The lines of a .env file"
              className="iii-cloud-val-area"
              value={text}
              rows={8}
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => setText(e.target.value)}
            />
            {text.trim() && !found.length ? (
              <p className="iii-cloud-val-note" role="status">
                No line looks like NAME=value. Paste lines such as API_KEY=abc123.
              </p>
            ) : null}
            {kept.length ? (
              <div className="iii-cloud-val-kept">
                <b>{plural(kept.length, 'name')} your compose file reads</b>
                {chips(
                  kept.map((e) => {
                    const r = replaces(e.name)
                    return {
                      name: e.name,
                      note: r ? `replaces the value set${r.updated_at ? ` ${when(r.updated_at)}` : ''}` : undefined,
                    }
                  }),
                  true,
                )}
              </div>
            ) : found.length ? (
              <p className="iii-cloud-val-note">None of these lines can be used here; each is listed below with why.</p>
            ) : null}
            {left.length ? (
              <div className="iii-cloud-val-kept">
                <b>{left.length} left out</b>
                {chips(left)}
              </div>
            ) : null}
            {unread.length ? (
              <Notice
                variant="warn"
                headline={`Multi-line value not read: ${unread.join(', ')}`}
                detail="A quote opens and never closes, so the value is not used. Close the quote, then paste again."
              />
            ) : null}
            <span className="iii-cloud-val-note">
              Each name keeps the kind it has; a new one is a secret, and you can change it in the list. Nothing is
              written until you save.
            </span>
          </div>
        ) : readOnly ? (
          <ReadOnly host={host} status={status} values={v} />
        ) : (
          <>
            {needed.length ? (
              <section aria-label="Needed">
                {group('Needed', needed.length, narrow ? 'the check waits' : 'the check waits for these')}
                <ul className="iii-cloud-val-rows">{needed.map(row)}</ul>
              </section>
            ) : null}
            {others.length ? (
              <section aria-label="Optional">
                {group(
                  'Optional',
                  others.length,
                  narrow ? 'empty is fine' : `left empty, ${env} deploys without them`,
                  <Button
                    size="sm"
                    variant="ghost"
                    className="iii-cloud-val-fold"
                    aria-expanded={open}
                    onClick={() => setFold(!open)}
                  >
                    {open ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
                    {open ? 'Hide' : 'Show'}
                  </Button>,
                )}
                {open ? (
                  <>
                    <ul className="iii-cloud-val-rows">{listed.map(row)}</ul>
                    {!every && others.length > listed.length ? (
                      <p className="iii-cloud-val-more">
                        {others.length - listed.length} more stay empty ·{' '}
                        <button type="button" className="iii-cloud-val-link" onClick={() => setEvery(true)}>
                          Show them
                        </button>
                      </p>
                    ) : null}
                  </>
                ) : null}
              </section>
            ) : null}
            {!needed.length && !others.length ? <p className="iii-cloud-val-lead">Nothing left to set here.</p> : null}
          </>
        )}
      </div>
      {tally?.failed ? (
        <p className="iii-cloud-val-note" role="status">
          {`${tally.ok} saved, ${tally.failed} not saved`}
        </p>
      ) : null}
      {error ? <ErrorPanel error={error} /> : null}
      <div className="iii-cloud-val-foot">
        {pasting ? (
          <>
            <span className="iii-cloud-val-sum" />
            <Button variant="secondary" onClick={() => setPasting(false)}>
              Back
            </Button>
            <Button variant="primary" disabled={!kept.length} onClick={apply}>
              {kept.length ? `Use these ${kept.length}` : 'Use these'}
            </Button>
          </>
        ) : (
          <>
            <span className="iii-cloud-val-sum">{sum}</span>
            <Button variant="secondary" className="iii-cloud-val-cancel" onClick={props.onClose}>
              {readOnly ? 'Close' : 'Cancel'}
            </Button>
            {readOnly ? null : (
              <Button variant="primary" disabled={off || !n} onClick={() => void save()}>
                {saving ? <Spinner /> : null}
                {saving ? 'Saving…' : n ? `Save ${n}${props.after ? ` ${props.after}` : ''}` : 'Save'}
              </Button>
            )}
          </>
        )}
      </div>
    </div>
  )
}

/** An API key, or production without Owner or Admin: the list only, and where to set the values instead. */
export function ReadOnly({ host, status, values }: { host: Host; status: Status; values: Values }) {
  const { busy, call } = useActions(host)
  const url = envPageUrl(status, 'config')
  if (values.save === 'role')
    return <Notice variant="info" headline="Changing production's secrets and variables takes Owner or Admin." />
  return (
    <Notice
      variant="info"
      headline="An API key can't write secrets and variables. Set them on iii cloud's website, or sign in with the browser."
      detail={
        <span className="iii-cloud-row iii-cloud-val-roacts">
          {url ? <cl.CloudLink href={url}>{values.environment}'s values in iii cloud</cl.CloudLink> : null}
          <Button
            size="sm"
            variant="secondary"
            disabled={busy === 'connect'}
            onClick={() => void call('connect', 'iii-cloud::connect', { method: 'browser' })}
          >
            Sign in with your browser
          </Button>
        </span>
      }
    />
  )
}
/** The Secret/Variable switch on every name. A source that fixes the kind (an address, an empty value, a copy, a kept value) shows it selected, with the other side inert and the reason in its title. */
function KindOf({
  item: i,
  pick: p,
  kind,
  saved,
  onKind,
}: {
  item: ValueItem
  pick: Pick
  kind: Kind
  saved: boolean
  onKind: (k: Kind) => void
}) {
  const copied = i.suggestions.find((s) => s.source === 'copy' && `copy:${s.environment_id}` === p.source)
  const fixed: { kind: Kind | ''; why: string } | null =
    p.source === 'env_url' || p.source === 'leave_empty'
      ? {
          kind: 'variable',
          why: p.source === 'env_url' ? 'An address is always a variable' : 'An empty value is a variable',
        }
      : copied?.source === 'copy'
        ? // The suggestion does not say the kind iii cloud will copy: neither side is selected.
          { kind: '', why: `Copied as ${copied.environment} has it` }
        : p.source === 'keep' || saved
          ? { kind: i.type, why: 'Kept as it is' }
          : null
  return (
    <SegmentedControl
      variant="radio"
      aria-label={`Kind of ${i.name}`}
      className="iii-cloud-val-kind cl-seg"
      value={(fixed ? fixed.kind : kind) as Kind}
      onChange={(k) => {
        if (!fixed) onKind(k)
      }}
      options={(['secret', 'variable'] as const).map((k) => ({
        value: k,
        label: k === 'secret' ? 'Secret' : 'Variable',
        icon: false as const,
        title: fixed && fixed.kind !== k ? fixed.why : undefined,
      }))}
    />
  )
}

/** One name: who reads it and its kind, where its value comes from and the field for it. */
function ValueRow({
  item: i,
  env,
  pick: p,
  kind,
  state,
  onPick,
  onKind,
}: {
  item: ValueItem
  env: string
  pick: Pick
  kind: Kind
  state: RowState | undefined
  onPick: (p: Pick) => void
  onKind: (k: Kind) => void
}) {
  const url = i.suggestions.find((s) => s.source === 'env_url')
  const file = fileOf(p)
  // A secret's multi-line value is shown only while the person asks (never by default).
  const [show, setShow] = useState(false)
  let field: ReactNode = null
  if (p.source === 'typed') {
    const label = `Value of ${i.name}`
    const secret = kind === 'secret'
    const toggle = (
      <button type="button" className="iii-cloud-val-link" onClick={() => onPick({ ...p, multi: !p.multi })}>
        {p.multi ? 'One line' : 'Multi-line'}
      </button>
    )
    field = p.multi ? (
      <span className="iii-cloud-val-multi">
        <ShadcnTextarea
          aria-label={label}
          className="iii-cloud-val-area"
          // A secret stays masked until the person shows it (a text area has no password type).
          data-masked={secret && !show ? '' : undefined}
          // Broadcast mode keeps it covered, also when it is shown.
          data-broadcast-field={secret ? '' : undefined}
          value={p.value ?? ''}
          rows={4}
          wrap="off"
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => onPick({ ...p, value: e.target.value })}
        />
        <span className="iii-cloud-val-note">
          {secret ? (
            <button type="button" className="iii-cloud-val-link" aria-pressed={show} onClick={() => setShow(!show)}>
              {show ? 'Hide' : 'Show'}
            </button>
          ) : null}
          {toggle}
        </span>
      </span>
    ) : (
      <span
        className="iii-cloud-val-one"
        onPaste={keepLineBreaks((text) => onPick({ ...p, multi: true, value: text }))}
      >
        <Input
          aria-label={label}
          type={secret ? 'password' : 'text'}
          placeholder={secret ? 'Paste the secret' : 'Value'}
          autoComplete="off"
          spellCheck={false}
          value={p.value ?? ''}
          onChange={(v) => onPick({ ...p, value: v })}
        />
        {toggle}
      </span>
    )
  } else if (file) {
    field = <span className="iii-cloud-val-fake">Read from {file} when you save</span>
  } else if (p.source === 'env_url' && url?.source === 'env_url') {
    field = (
      <span className="iii-cloud-val-fake">
        <Mono>{url.url}</Mono>
      </span>
    )
  } else if (p.source.startsWith('copy:')) {
    const from = i.suggestions.find((s) => s.source === 'copy' && `copy:${s.environment_id}` === p.source)
    field = (
      <span className="iii-cloud-val-fake">
        {from?.source === 'copy' ? from.environment : 'the other environment'}'s value, copied inside iii cloud
      </span>
    )
  } else if (p.source === 'leave_empty') {
    field = <span className="iii-cloud-val-fake">Saved as an empty variable</span>
  } else if (p.source === 'keep') {
    field = <span className="iii-cloud-val-fake">Kept as it is</span>
  }
  const notes = [
    i.asked ? `Your agent: “${i.asked.description}”` : null,
    // Read through the secrets worker: iii cloud puts the value in that worker's vault for the containers that name it.
    i.vault ? `read through the secrets worker (${i.vault})` : null,
    // A copy stays in iii cloud: the local run's .env gets only what is typed or read from a file. A name the run
    // takes from elsewhere (the secrets worker) needs nothing typed.
    p.source.startsWith('copy:') && i.need === 'required' && i.here !== 'not_needed'
      ? 'iii cloud only; the local run needs it typed.'
      : null,
    // What the local run has for it (saving a typed or file value writes the run's .env).
    unsetHere(i) && state?.s !== 'saved' ? 'needed for the local run' : null,
    i.here === 'from_file' && i.here_file ? `the local run takes it from ${i.here_file}` : null,
    i.in_cloud === 'unknown' ? "iii cloud's value could not be read" : null,
    p.multi && p.source === 'typed' ? 'Multi-line: a key or JSON keeps its line breaks.' : null,
    state?.s === 'saved' ? (state.note ? valueMessage(state.note, { env, name: i.name }) : 'Saved · just now') : null,
  ].filter((x): x is string => !!x)
  const fixedHere = missingHere(i) || !!i.invalid_name
  return (
    <li className="iii-cloud-val-row" data-state={state?.s} data-name={i.name}>
      <span className="iii-cloud-val-name">
        <span className="iii-cloud-val-key">
          <Mono>{breakable(i.name)}</Mono>
        </span>
        <span className="iii-cloud-val-reads">
          {i.containers.length ? `${i.containers.join(', ')} reads it` : 'Asked by your agent'}
        </span>
      </span>
      {i.filled_by_agent && state?.s !== 'saved' ? (
        <Chip tone="warning" className="iii-cloud-val-filled">
          {i.filled_by_agent === 'generate'
            ? 'Generated by your agent'
            : 'Placeholder from your agent: replace it before real use'}
        </Chip>
      ) : null}
      <span className="iii-cloud-val-kindcell">
        {fixedHere ? null : <KindOf item={i} pick={p} kind={kind} saved={state?.s === 'saved'} onKind={onKind} />}
      </span>
      {missingHere(i) ? (
        // iii cloud has it: no Replace, no typing, no source. What fixes it is on this machine.
        <span className="iii-cloud-val-wide iii-cloud-val-note">
          Set in iii cloud, missing on this machine. Add it to an env file of your folder (the run reads{' '}
          {runFiles(env).join(', ')}), or skip it for now on the check.
        </span>
      ) : i.invalid_name ? (
        // iii cloud can't store this name: nothing to pick, nothing to type; why, said faint.
        <span className="iii-cloud-val-wide iii-cloud-val-note">{i.invalid_name}</span>
      ) : (
        <>
          <span className="iii-cloud-val-pick">
            <Select
              className="iii-cloud-val-select"
              aria-label={`Where ${i.name} comes from`}
              value={p.source}
              options={options(i)}
              onChange={(source: string) => onPick(source === 'typed' ? { source, value: '' } : { source })}
            />
          </span>
          <span className="iii-cloud-val-field">{field}</span>
        </>
      )}
      {notes.length || state?.s === 'saving' || state?.s === 'error' ? (
        <span className="iii-cloud-val-extra">
          {notes.map((t) => (
            <span key={t} className="iii-cloud-val-note">
              {t}
            </span>
          ))}
          {state?.s === 'saving' ? (
            <span className="iii-cloud-val-note">
              <Spinner />
              Saving…
            </span>
          ) : null}
          {state?.s === 'error' ? (
            <span className="iii-cloud-val-err" role="alert">
              <CircleAlert aria-hidden />
              <span>
                <b>Not saved.</b>{' '}
                {state.error
                  ? valueMessage(state.error, { env, name: i.name, file: state.file })
                  : "iii cloud didn't take it."}{' '}
                It stays chosen for the next Save.
              </span>
            </span>
          ) : null}
        </span>
      ) : null}
    </li>
  )
}

/** The editor in a dialog (the check's, the secrets place's): "Secrets & variables for test", the names, Save or Cancel. On a phone it fills the screen. */
export function ValuesDialog({
  onClose: closed,
  onSaved,
  onChanged,
  ...p
}: Omit<ValuesEditorProps, 'onClose' | 'onAttempt'> & {
  onClose: () => void
  /** The dialog closed after a save that reached the worker (even a partly refused one). */
  onChanged?: () => void
}) {
  // Esc, a click outside and Cancel ask first while a row holds a typed value.
  const [draft, setDraft] = useState(false)
  const [ask, setAsk] = useState(false)
  const attempted = useRef(false)
  const act = useActions(p.host)
  // The page's own sign-in notice is behind the modal: it is said here, where the person is.
  const signedOut = signInRequired(p.status) || needsConnect(p.status)
  const onClose = () => {
    if (attempted.current) onChanged?.()
    closed()
  }
  const close = () => (draft ? setAsk(true) : onClose())
  return (
    <>
      <Dialog open onOpenChange={(open) => (open ? undefined : close())}>
        <DialogContent showCloseButton={false} className="iii-cloud-vdialog" data-narrow={p.narrow ? '' : undefined}>
          {p.status.connection.status === 'waiting' ? (
            // The browser sign-in started here waits for its code: shown here, not behind the dialog.
            <ConnectView host={p.host} connection={p.status.connection} />
          ) : signedOut ? (
            <Notice
              variant="alert"
              headline="Sign in to iii cloud again"
              detail="What you typed stays here. Sign in, then save it."
              action={
                <Button
                  variant="primary"
                  size="sm"
                  disabled={!!act.busy}
                  onClick={() => void act.call('connect', 'iii-cloud::connect', { method: 'browser' })}
                >
                  Sign in again
                </Button>
              }
            />
          ) : null}
          <ValuesEditor
            {...p}
            onDraft={setDraft}
            onAttempt={() => {
              attempted.current = true
            }}
            onClose={close}
            onSaved={(results) => {
              onClose()
              onSaved?.(results)
            }}
          />
        </DialogContent>
      </Dialog>
      <ConfirmDialog
        open={ask}
        onOpenChange={(open) => {
          if (!open) setAsk(false)
        }}
        title="Close without saving?"
        description="What you typed is not saved, and it is gone once this closes."
        confirmLabel="Close and discard"
        cancelLabel="Keep editing"
        onConfirm={onClose}
      />
    </>
  )
}
