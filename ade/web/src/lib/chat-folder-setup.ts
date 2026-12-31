/**
 * The worktree a starting chat waits for, followed step by step: what the
 * card in the chat shows, what the person decides there, and how a page that
 * was reloaded in the middle finds it again. `chat-start.ts` says when one is
 * made.
 *
 * What the browser keeps is this tab's (`sessionStorage`), as the message
 * itself is (`held-message.ts`).
 */
import type { CreatedWorktree } from '@/lib/chat-worktree'
import { errText } from '@/lib/errors'
import {
  type FolderSetup,
  newerSetup,
  parseFolderSetup,
} from '@/lib/folder-setup'
import { getIiiClient } from '@/lib/iii-client'

const CREATE_FUNCTION_ID = 'shell::worktree::create'
export const SETUP_GET_FUNCTION_ID = 'shell::worktree::setup::get'
const SETUP_CANCEL_FUNCTION_ID = 'shell::worktree::setup::cancel'
const SETUP_CHANGED_FUNCTION_ID = 'shell::worktree::setup::on-changed'
/** Outwaits the worker's own limits for a fetch and a checkout. */
export const CREATE_TIMEOUT_MS = 660_000
/** The IDE worker's code for a folder it can make no worktree of. */
export const NO_WORKTREE = 'S223'
/** Between two looks at one whose call this page no longer waits for. */
const LOOK_AGAIN_MS = 1_000
/** How long the call's own answer may take behind the news of a failure. */
const ANSWER_MS = 5_000
/** Looks without an answer until the worker counts as gone. */
const LOOKS = 60

/** `local`: go on in the folder itself. `stop`: give the message back. */
export type SetupChoice = 'local' | 'again' | 'stop'

interface Followed {
  id: string
  shown: FolderSetup | null
  /** The worker's word that it failed, until the call says how: a folder that
      can have none is no failure to show. */
  failure?: FolderSetup
  /** The call has ended without a worktree: only news can still move it. */
  over?: boolean
  /** The person has decided: nothing it says is shown any more. */
  closed?: boolean
  choice: Promise<SetupChoice>
  choose: (choice: SetupChoice) => void
  /** The worktree, once the worker says that it is there. */
  made: Promise<CreatedWorktree>
  ready: (made: CreatedWorktree) => void
  /** The worker said that it failed, and the call's own answer is lost. */
  lost: Promise<unknown>
  lose: (error: unknown) => void
}

const followed = new Map<string, Followed>()
const listeners = new Set<() => void>()
const changed = () => {
  for (const listener of listeners) listener()
}

export function onFolderSetups(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** What the chat's card shows; null while there is nothing to show. */
export function folderSetup(chatId: string): FolderSetup | null {
  return followed.get(chatId)?.shown ?? null
}

/** What the person decided. False when the chat waits for no worktree. */
export function chooseSetup(chatId: string, choice: SetupChoice): boolean {
  const one = followed.get(chatId)
  one?.choose(choice)
  return one !== undefined
}

function follow(chatId: string, id: string): Followed {
  let choose: Followed['choose'] = () => {}
  const choice = new Promise<SetupChoice>((resolve) => {
    choose = resolve
  })
  let ready: Followed['ready'] = () => {}
  const made = new Promise<CreatedWorktree>((resolve) => {
    ready = resolve
  })
  let lose: Followed['lose'] = () => {}
  const lost = new Promise<unknown>((resolve) => {
    lose = resolve
  })
  const one = { id, shown: null, choice, choose, made, ready, lost, lose }
  followed.set(chatId, one)
  changed()
  return one
}

function show(one: Followed, { setup, answer }: Told): void {
  if (setup?.id !== one.id || one.closed) return
  if (setup.phase === 'failed') {
    one.failure = setup
    const error = new Failed(setup.error)
    if (one.over) showFailure(one, error)
    else setTimeout(() => one.lose(error), ANSWER_MS)
    return
  }
  one.shown = newerSetup(one.shown, setup)
  if (setup.phase === 'done' && answer) one.ready(answer)
  changed()
}

/** What the worker says of one. */
interface Told {
  setup: FolderSetup | null
  answer?: CreatedWorktree
}

function told(raw: unknown): Told {
  const { answer } = (raw ?? {}) as Pick<Told, 'answer'>
  return { setup: parseFolderSetup(raw), ...(answer ? { answer } : {}) }
}

/* ── what a reload finds ────────────────────────────────────────────── */

const KEY = 'iii-chat-setup:'

interface Stored {
  id: string
  /** What it was made from: another folder gets another worktree. */
  from: string
  /** The message was on its way, not back in the composer. */
  going: boolean
}

function stored(chatId: string): Stored | null {
  try {
    const kept = JSON.parse(sessionStorage.getItem(KEY + chatId) ?? 'null')
    return typeof kept?.id === 'string' && typeof kept.from === 'string'
      ? { id: kept.id, from: kept.from, going: kept.going === true }
      : null
  } catch {
    return null
  }
}

function store(chatId: string, kept: Stored | null): void {
  try {
    if (kept) sessionStorage.setItem(KEY + chatId, JSON.stringify(kept))
    else sessionStorage.removeItem(KEY + chatId)
  } catch {
    // Then only a reload in the middle doesn't find it.
  }
}

/** The chat has its session: the worktree is taken. */
export function forgetSetup(chatId: string): void {
  store(chatId, null)
}

/** The chat is deleted, maybe before this page went on with it. */
export function dropSetup(chatId: string): void {
  const kept = stored(chatId)
  if (!kept) return
  void claim(chatId).then(async (mine) => {
    // In a copy of the tab it may still be the other one's.
    if (mine) await cancel(chatId, kept.id)
    endSetup(chatId)
    forgetSetup(chatId)
  })
}

/** The start is over, however it ended: no card any more. A worktree that
    was made and not taken is still found by the next try. */
export function endSetup(chatId: string): void {
  if (followed.delete(chatId)) changed()
  const kept = stored(chatId)
  if (kept) store(chatId, { ...kept, going: false })
  releases.get(chatId)?.()
  releases.delete(chatId)
}

/* A tab that was duplicated has a copy of all this. The message goes out of
   the one that has the lock, which a reload gives up. */

const releases = new Map<string, () => void>()

async function claim(chatId: string): Promise<boolean> {
  if (releases.has(chatId)) return true
  // Only on a secure page. Without it nobody can say which tab is meant.
  if (!navigator.locks) return false
  return new Promise((resolve) => {
    navigator.locks
      .request(KEY + chatId, { ifAvailable: true }, (lock) => {
        resolve(lock !== null)
        if (lock)
          return new Promise<void>((release) => releases.set(chatId, release))
      })
      .catch(() => resolve(false))
  })
}

/** Those being asked for right now: a view can open twice at once. */
const resumes = new Map<string, Promise<boolean>>()
/** Sent by this page, by itself or by hand: what comes back stays back. */
const used = new Set<string>()
/** How long after a reload a message still goes out behind a worktree that is
    done by then: later nobody expects it any more. */
const EXPECTED_MS = 60_000

/**
 * Whether the page was reloaded while the chat's message waited for its
 * worktree, and this tab goes on with it: until `spendResume`. Asked anew by
 * each view that opens.
 */
export function resumesSetup(chatId: string): Promise<boolean> {
  const known = resumes.get(chatId)
  if (known) return known
  const asked = find(chatId).finally(() => resumes.delete(chatId))
  resumes.set(chatId, asked)
  return asked
}

/** A message of the chat goes out of this page. */
export function spendResume(chatId: string): void {
  used.add(chatId)
}

async function find(chatId: string): Promise<boolean> {
  const kept = stored(chatId)
  if (!kept?.going || used.has(chatId)) return false
  const goes = (await claim(chatId)) && (await waitsFor(kept.id))
  // Sent by hand meanwhile: that send has it now.
  if (used.has(chatId)) return false
  // The message is the person's again, here and after another reload. The
  // worktree is still found by its next send.
  if (!goes) endSetup(chatId)
  return goes
}

async function waitsFor(id: string): Promise<boolean> {
  for (let look = 0; look < 10; look++) {
    try {
      const { setup } = await ask(SETUP_GET_FUNCTION_ID, id)
      if (setup?.phase === 'done') return performance.now() < EXPECTED_MS
      return setup?.phase === 'running' || setup?.phase === 'failed'
    } catch {
      // The page can be back before the worker is.
      await new Promise((resolve) => setTimeout(resolve, LOOK_AGAIN_MS))
    }
  }
  return false
}

/* ── making one ─────────────────────────────────────────────────────── */

async function ask(functionId: string, id: string): Promise<Told> {
  const client = await getIiiClient()
  const said = await client.call<{ setup?: unknown }>(functionId, { id })
  return told(said?.setup)
}

/** News of it, until the returned function is called. */
async function listen(one: Followed): Promise<() => void> {
  const client = await getIiiClient()
  const name = `worktree-setup-${one.id}`
  const offs = [client.on(name, (raw) => show(one, told(raw)))]
  try {
    offs.push(
      client.observe(
        {
          function_id: SETUP_CHANGED_FUNCTION_ID,
          filters: { 'input.id': { $eq: one.id } },
        },
        `${name}::${client.browserId}`,
      ),
    )
  } catch {
    // Its steps don't move then; the end still comes.
  }
  return () => {
    for (const off of offs) off()
  }
}

/** Its end, by looking: the call was another page's, or got lost. Null for
    one that was cancelled, or that nobody knows any more. */
async function ended(one: Followed): Promise<CreatedWorktree | null> {
  let misses = 0
  for (;;) {
    try {
      const said = await ask(SETUP_GET_FUNCTION_ID, one.id)
      const { setup } = said
      misses = 0
      show(one, said)
      if (!setup || setup.phase === 'cancelled') return null
      if (setup.phase === 'done') return said.answer ?? null
      if (setup.phase === 'failed') throw new Failed(setup.error)
    } catch (err) {
      misses += 1
      if (err instanceof Failed || misses >= LOOKS) throw err
    }
    // Nobody waits for it any more.
    if (![...followed.values()].includes(one)) return null
    await new Promise((resolve) => setTimeout(resolve, LOOK_AGAIN_MS))
  }
}
class Failed extends Error {}

async function created(
  one: Followed,
  request: { path: string; from_remote: boolean },
): Promise<CreatedWorktree | null> {
  const client = await getIiiClient()
  try {
    const made = client.call<CreatedWorktree>(
      CREATE_FUNCTION_ID,
      { ...request, setup: one.id },
      { timeoutMs: CREATE_TIMEOUT_MS },
    )
    void ask(SETUP_GET_FUNCTION_ID, one.id).then(
      (said) => show(one, said),
      () => undefined,
    )
    return await made
  } catch (err) {
    if (hasNone(err)) throw err
    // The connection can go while the worker works on.
    const now = await ask(SETUP_GET_FUNCTION_ID, one.id).catch(() => null)
    const phase = now?.setup?.phase
    if (phase === 'running' || phase === 'done') return ended(one)
    if (now) show(one, now)
    throw err
  }
}

const hasNone = (err: unknown) =>
  (err as { code?: unknown } | null)?.code === NO_WORKTREE

function showFailure(one: Followed, err: unknown): void {
  const shown = one.failure ?? one.shown
  const now = Date.now()
  const steps = (shown?.steps ?? []).map((step) =>
    step.status === 'running'
      ? { ...step, status: 'failed' as const, endedAt: now }
      : step,
  )
  const error = errText(err).replace(/^S\d+: /, '')
  const endedAt = one.failure?.endedAt ?? now
  const failed = { id: one.id, phase: 'failed' as const, endedAt }
  one.shown = { revision: 0, startedAt: now, ...shown, ...failed, steps, error }
  changed()
}

/**
 * The chat's worktree, once it is there. A failure stays in the card until
 * the person decides, and only a folder that can have none (`NO_WORKTREE`)
 * and a Stop throw. `from` names what it is made from; one that a page before
 * this one started from the same is used.
 */
export async function followedWorktree(
  chatId: string,
  request: { path: string; from_remote: boolean },
  from: string,
): Promise<CreatedWorktree | 'local'> {
  const kept = stored(chatId)
  let known = kept?.from === from ? kept.id : null
  if (kept && !known) void cancel(chatId, kept.id)
  for (;;) {
    const id = known ?? crypto.randomUUID()
    const one = follow(chatId, id)
    store(chatId, { id, from, going: true })
    void claim(chatId)
    const off = await listen(one)
    let choice: SetupChoice
    const decided = one.choice.then((choice) => ({ choice }))
    // The worker can say it before the call's own answer, or without one.
    const ready = one.made.then((made) => ({ made }))
    try {
      let end = await Promise.race([
        decided,
        ready,
        one.lost.then((error) => ({ error })),
        (known ? ended(one) : created(one, request)).then(
          (made) => ({ made }),
          (error: unknown) => ({ error }),
        ),
      ])
      if ('error' in end) {
        if (hasNone(end.error)) {
          forgetSetup(chatId)
          throw end.error
        }
        one.over = true
        showFailure(one, end.error)
        end = await Promise.race([decided, ready])
      }
      if ('made' in end) {
        if (end.made) return end.made
        // It is gone with its worker, or was cancelled: a new one.
        known = null
        continue
      }
      choice = end.choice
      one.closed = true
      void cancel(chatId, id)
    } finally {
      off()
    }
    if (choice === 'local') {
      forgetSetup(chatId)
      one.shown = null
      changed()
      return 'local'
    }
    if (choice === 'stop') throw new Error('it was stopped')
    known = null
  }
}

/** One that was done in this very moment stays, for the next try. */
async function cancel(chatId: string, id: string): Promise<void> {
  const said = await ask(SETUP_CANCEL_FUNCTION_ID, id).catch(() => null)
  if (said?.setup?.phase !== 'done' && stored(chatId)?.id === id)
    forgetSetup(chatId)
}

/** As after a reload, which leaves only what the browser stored. */
export function reloadSetupsForTests(): void {
  followed.clear()
  resumes.clear()
  used.clear()
  for (const release of releases.values()) release()
  releases.clear()
}
