/**
 * What iii cloud's worker says of the fixes of this machine, as much of it as Needs you shows: a ready fix is told by its
 * changes, in its agent's words, and by what is known of each test.
 */
import type { Host } from '@iii-dev/console-ui'
import { useEffect, useId, useMemo, useRef, useState } from 'react'
import type { ActivitySummary, AttentionItem } from './types'

export interface FixFile {
  file: string
  /** Lines. Absent: the file isn't text. */
  added?: number
  removed?: number
  is?: 'new' | 'deleted'
}

export interface FixChange {
  /** The agent's words. Absent: it said nothing of these files. */
  what?: string
  files: FixFile[]
  /** `seen`: this machine saw the test pass. `said`: only the agent says so. Absent: nobody said. */
  tested?: string
  /** What the fix is about, where it isn't the first of them. */
  main?: boolean
  /** Not as it was when the person last wrote to its agent. */
  after_message?: boolean
  /** The person's own commits changed these files, and the agent didn't. */
  yours?: boolean
}

export interface Fix {
  handoff_id: string
  session_id: string
  environment_id: string
  deployment_number?: number | null
  worker?: string | null
  about?: string
  state: string
  commit?: string | null
  pull_url?: string | null
  /** The one its deploy merges. None where it isn't production. */
  pull_request?: number | null
  /** The main one first, or what is new since the person wrote. Absent from an older worker. */
  changes?: FixChange[]
  /** The files that aren't in `changes`. */
  more_files?: number
  /** With `working`: it was ready, and its agent is on what the person wrote since. `changes` are of what was ready. */
  on_message?: boolean
  /** With `ready`: it is not what it was when the person last wrote about it, or it is the same. */
  after_message?: string | null
  /** What was ready then and isn't in it any more. */
  taken_out?: FixChange[]
  /** The deployment that has it, once it was put up. */
  deployed?: string | null
  checked_at?: string | null
}

export type Tested = 'seen' | 'said' | 'no' | 'unknown'
/** What this version doesn't know of a test is not known. */
export const testedOf = (change: Pick<FixChange, 'tested'> | undefined): Tested =>
  change?.tested === 'seen' || change?.tested === 'said' || change?.tested === 'no' ? change.tested : 'unknown'

/** The change that says whether the fix itself was tested: the first one, unless another is marked. */
export const mainOf = (fix: Pick<Fix, 'changes'>): FixChange | undefined =>
  fix.changes?.find((c) => c.main) ?? fix.changes?.[0]

/** Of the main change: whether what broke was tested, apart from the app building and starting. */
export const FIX_TESTED: Record<Tested, string> = {
  seen: 'The fix itself was tested',
  said: 'Its agent says it tested the fix',
  no: "The fix itself wasn't tested",
  unknown: 'Not known if the fix was tested',
}
/** Of one change of the list. */
export const CHANGE_TESTED: Record<Tested, string> = {
  seen: 'Tested',
  said: 'Its agent says it tested this',
  no: 'Not tested',
  unknown: 'Not known if it was tested',
}

/** A fix is ready only once the app ran here and stayed up, on its very commit. */
export const checkedWords = (machine: string | null | undefined): string =>
  `Builds and starts on ${machine || 'this machine'}`

export const ON_MESSAGE = 'Its agent is on your message'

/** What its button does, for who points at it or hears it. */
export const deployHint = (fix: Pick<Fix, 'pull_request'>): string | undefined =>
  fix.pull_request ? `Merges PR #${fix.pull_request} and puts it live` : undefined

export const fixTitle = (fix: Pick<Fix, 'deployment_number' | 'worker'>): string =>
  `Fix ${fix.deployment_number ? `#${fix.deployment_number} ` : fix.worker ? `for ${fix.worker} ` : ''}ready`

type About = { environment?: string; about?: string; commit?: string }
const aboutOf = (item: Pick<AttentionItem, 'subject'>): About | null => {
  if (item.subject?.type !== 'fix') return null
  try {
    return JSON.parse(item.subject.value) as About
  } catch {
    return null
  }
}
const isOf = (of: About, fix: Fix) => fix.environment_id === of.environment && (fix.about ?? '') === (of.about ?? '')

/** The work of an item whose agent is on what the person wrote. */
const onMessage = (item: Pick<AttentionItem, 'subject'>, fixes: readonly Fix[]): Fix | null => {
  const of = aboutOf(item)
  return (of && fixes.find((f) => f.on_message && isOf(of, f))) ?? null
}

/**
 * The fix an item of Needs you is about, when its changes are known, or while its agent is on a message. Commits of the
 * person's keep their own row but then.
 */
export function fixOfItem(item: Pick<AttentionItem, 'subject'>, fixes: readonly Fix[]): Fix | null {
  const of = aboutOf(item)
  if (!of) return null
  const ready = (f: Fix) =>
    f.state === 'ready' &&
    f.about !== 'unpublished' &&
    !!f.commit &&
    f.environment_id === of.environment &&
    (of.commit ? f.commit === of.commit : isOf(of, f)) &&
    !!f.changes?.length
  return onMessage(item, fixes) ?? fixes.find(ready) ?? null
}

/** Nothing deploys a fix while its agent is on what the person wrote, wherever its item is shown. */
export const withoutDeploy = (items: AttentionItem[], fixes: readonly Fix[]): AttentionItem[] =>
  fixes.some((f) => f.on_message) ? items.map((i) => (onMessage(i, fixes) ? { ...i, actions: [] } : i)) : items

const CHANGING = 'fix-on-message:'
export const isChanging = (item: Pick<AttentionItem, 'id'>) => item.id.startsWith(CHANGING)

/** The machine closes the item of a fix at the message: what keeps its row until the agent is done. */
export const changingItems = (
  items: readonly AttentionItem[],
  fixes: readonly Fix[],
  works: readonly Pick<ActivitySummary, 'id' | 'project_id'>[],
): AttentionItem[] =>
  fixes
    .filter((f) => f.on_message && !items.some((i) => onMessage(i, [f])))
    .map((f) => {
      // An activity's id ends in the one of its session.
      const work = works.find((a) => a.id.endsWith(`:${f.session_id}`))
      return {
        id: `${CHANGING}${f.handoff_id}`,
        activity_id: work?.id ?? null,
        project_id: work?.project_id ?? null,
        source: 'iii-cloud',
        kind: 'action_required',
        severity: 'warning',
        waits: true,
        title: null,
        description: null,
        actions: [],
        state: 'open',
        // Where its item was, by when it got ready.
        created_at: Date.parse(f.checked_at ?? '') || null,
        subject: { type: 'fix', value: JSON.stringify({ environment: f.environment_id, about: f.about }) },
      }
    })

/** An entry of a chat is the person's: what a worker or the harness writes there has an origin that says so. */
const isTheirs = (origin?: Record<string, unknown> | null) => !origin || 'person_text' in origin

type Heard = { session_id: string; status?: string; origin?: Record<string, unknown> | null }

/**
 * `fixes`, with the ready one whose agent the person has just written to as the machine will say it a moment later:
 * nothing offers its deploy from the message on (D-331). That ends when the machine says it, or, of a message it had
 * nothing to say of, with the turn. `read` reads the fixes again.
 */
export function useOnMessage(host: Host, fixes: readonly Fix[], read: () => unknown): Fix[] {
  const [wrote, setWrote] = useState<ReadonlyMap<string, 'on' | 'over'>>(new Map())
  const fn = `iii::control-plane-ui::fixes-wrote-${useId()}`
  const latest = useRef(read)
  latest.current = read
  const chats = [...new Set(fixes.filter((f) => f.state === 'ready' && !f.deployed).map((f) => f.session_id))]
  const known = useRef(chats)
  known.current = chats
  const waits = useRef(wrote)
  waits.current = wrote
  const listens = JSON.stringify(chats.sort())
  useEffect(() => {
    const sessions = JSON.parse(listens) as string[]
    if (!sessions.length) return
    const timers = new Map<string, ReturnType<typeof setTimeout>>()
    const over = (session: string) => {
      clearTimeout(timers.get(session))
      setWrote((now) => (now.has(session) ? new Map(now).set(session, 'over') : now))
      void latest.current()
    }
    const offs = [
      host.iii.on<Heard>(`${fn}-said`, (e) => {
        if (!known.current.includes(e?.session_id) || !isTheirs(e.origin)) return
        setWrote((now) => new Map(now).set(e.session_id, 'on'))
        // An event may be lost: the button doesn't stay away for that.
        clearTimeout(timers.get(e.session_id))
        timers.set(
          e.session_id,
          setTimeout(() => over(e.session_id), 60_000),
        )
      }),
      host.iii.on<Heard>(`${fn}-turn`, (e) => {
        if (e && e.status !== 'working' && waits.current.has(e.session_id)) over(e.session_id)
      }),
      host.iii.observe(
        {
          function_id: 'session::on-message-added',
          filters: { 'input.session_id': { $in: sessions }, 'input.message.role': { $in: ['user'] } },
        },
        `${fn}-said::${host.iii.browserId}`,
      ),
      host.iii.observe(
        { function_id: 'session::on-status-changed', filters: { 'input.session_id': { $in: sessions } } },
        `${fn}-turn::${host.iii.browserId}`,
      ),
    ]
    return () => {
      for (const off of offs) off()
      for (const timer of timers.values()) clearTimeout(timer)
    }
  }, [host, fn, listens])
  // Each read says what became of the message.
  useEffect(() => {
    setWrote((now) => {
      const left = [...now].filter(([session, is]) => is === 'on' && known.current.includes(session))
      return left.length === now.size ? now : new Map(left)
    })
  }, [fixes])
  return useMemo(
    () =>
      fixes.map((f) =>
        f.state === 'ready' && !f.deployed && wrote.has(f.session_id) ? { ...f, on_message: true } : f,
      ),
    [fixes, wrote],
  )
}

/** What the item says and the row doesn't: why the last try was refused, a cause that wasn't found, commits left out. */
export function fixNote(description: string | null): string | null {
  if (!description) return null
  if (/Checked on this machine\. Deploy it to /.test(description))
    return /Leaves out your .*$/s.exec(description)?.[0] ?? null
  return /Checked, but the cause wasn't found\..*$/s.exec(description)?.[0] ?? description
}
