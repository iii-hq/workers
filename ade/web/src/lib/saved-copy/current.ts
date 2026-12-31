import { bootEngineId } from '../engine-storage'
import { engineWsOverride, HOME_ENGINE_ID } from '../engines'
import { getIiiClient } from '../iii-client'
import { isSavedCopyOn } from './setting'
import { forgetSavedCopy, openSavedCopy, type SavedCopy } from './store'

/**
 * Whose copy this page may show and write.
 *
 * Another project can take over the address at any moment, and for a while
 * two connections of one page can reach two projects. So:
 *
 * - **Shown** is the copy of whoever has the address now, asked over a new
 *   connection each time. Live records and lists also need the engine to agree.
 * - **Saved** is only what came over an engine connection that itself said
 *   whose it is, by the same id.
 * - The page's list keeps what earlier connections brought. One of them that
 *   said another id, or ended without saying any, leaves this page unable to
 *   tell whose chats it holds: it shows and saves nothing more. That is
 *   followed while the setting is off, too: it may be turned on later.
 */
const ID_FUNCTION = 'ade::copy-id'
const ASK_MS = 5_000
/** After an engine restart the page may be back before the ADE's worker is. */
const TRIES = 10
const RETRY_MS = 1_000

/** The first id anybody said on this page. */
let page: string | null = null
let doubt = false
const doubters = new Set<() => void>()
/** Counts every change of the engine connection. */
let connection = 0
/** Whether the current connection is this page's, once it has said so. */
let mine: Promise<boolean> = Promise.resolve(false)
let undecided = false
let watching = false
let opened: SavedCopy | null = null

/** Nobody can tell any more whose chats this page holds: what it shows of the
 *  copy goes. */
function startDoubt(): void {
  if (doubt) return
  doubt = true
  for (const listener of [...doubters]) listener()
}

/** Run `listener` once the copy that is shown may be somebody else's. */
export function onSavedCopyInDoubt(listener: () => void): () => void {
  doubters.add(listener)
  return () => {
    doubters.delete(listener)
  }
}

/** Whether this page can no longer tell whose chats it holds. */
export const isSavedCopyInDoubt = () => doubt

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/** A saved engine and a build with an engine of its own are not the one the
 * ADE worker behind this address speaks for. */
function isHome(): boolean {
  return bootEngineId() === HOME_ENGINE_ID && !engineWsOverride()
}

function heard(id: unknown): boolean {
  if (typeof id !== 'string' || !id) return false
  page ??= id
  if (id !== page) startDoubt()
  return !doubt
}

function pageCopy(): SavedCopy | null {
  if (!page || doubt) return null
  opened ??= openSavedCopy(page)
  return opened
}

/** Who has the address now. Always a new connection, unlike a request. */
function askAddress(): Promise<string | null> {
  return new Promise((resolve) => {
    const url = new URL('./ws/copy-id', window.location.href)
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
    url.search = ''
    url.hash = ''
    const socket = new WebSocket(url)
    const done = (id: string | null) => {
      clearTimeout(timer)
      socket.close()
      resolve(id)
    }
    const timer = setTimeout(() => done(null), ASK_MS)
    socket.onmessage = ({ data }) =>
      done(typeof data === 'string' ? data : null)
    // An older ADE worker doesn't know the address, or nobody is there.
    socket.onerror = () => done(null)
    socket.onclose = () => done(null)
  })
}

/** The copy to show, or `null`: nobody, or somebody else, has the address. */
export async function savedCopyToShow(): Promise<SavedCopy | null> {
  if (!isSavedCopyOn() || !isHome()) return null
  const id = await askAddress().catch(() => null)
  return heard(id) && isSavedCopyOn() ? pageCopy() : null
}

/** The engine connection that brought the live chat must agree with the address. */
export async function savedCopyMatchesEngine(
  copy: SavedCopy,
): Promise<boolean> {
  const here = connection
  return (
    (await mine) &&
    here === connection &&
    isSavedCopyOn() &&
    copy === pageCopy()
  )
}

/** From now on every engine connection is asked whose it is. */
export function watchSavedCopy(): void {
  if (watching || !isHome()) return
  watching = true
  getIiiClient()
    .then((client) => {
      const ask = async (here: number): Promise<boolean> => {
        for (let n = 0; n < TRIES && here === connection; n += 1) {
          if (n > 0) await sleep(RETRY_MS)
          const said = await client
            .call<{ id?: unknown }>(ID_FUNCTION, {}, { timeoutMs: ASK_MS })
            .catch(() => null)
          // An answer that came after a change may be the next one's.
          if (here !== connection) return false
          if (!said) continue
          undecided = false
          if (!heard(said.id)) startDoubt()
          return !doubt
        }
        if (here === connection) {
          undecided = false
          startDoubt()
        }
        return false
      }
      client.addConnectionStateListener((state) => {
        connection += 1
        if (undecided) startDoubt()
        undecided = state === 'connected'
        mine = undecided ? ask(connection) : Promise.resolve(false)
      })
    })
    .catch(() => {
      watching = false
    })
}

/**
 * Run `write` on the copy, if everything this page holds is sure to be this
 * engine's. Check `current` again after waiting for a reply from the engine.
 */
export async function writeSavedCopy(
  write: (copy: SavedCopy, current: () => boolean) => Promise<boolean>,
): Promise<boolean> {
  const here = connection
  const sure = await mine
  if (!sure || here !== connection || !isSavedCopyOn()) return false
  const copy = pageCopy()
  if (!copy) return false
  const stored = await write(
    copy,
    () => here === connection && !doubt && isSavedCopyOn(),
  )
  if (isSavedCopyOn()) return stored
  // Turned off meanwhile: nothing of it stays.
  await forgetSavedCopy()
  return false
}

/**
 * A deleted chat leaves the copy at once, for every open tab, also when this
 * page is not sure whose copy it is. A page that is sure leaves another
 * engine's alone: a chat there can have the same id.
 */
export function forgetSavedChats(sessionIds: readonly string[]): void {
  if (!isSavedCopyOn() || !isHome()) return
  const at = Date.now()
  // Whose connection it is can take a minute to hear, and the tab may be closed
  // by then. After that once more: a save may have waited for the same answer.
  if (undecided)
    void openSavedCopy(doubt ? '' : (page ?? '')).deleteChats(sessionIds, at)
  void mine.then((sure) => {
    // Turned off meanwhile: not even a mark stays.
    if (!isSavedCopyOn()) return
    return ((sure && pageCopy()) || openSavedCopy('')).deleteChats(
      sessionIds,
      at,
    )
  })
}

/** Off, but still there: turned off while another tab was writing. */
export function tidySavedCopy(): void {
  if (!isSavedCopyOn()) void forgetSavedCopy()
}

/** Tests: a page that was just opened. */
export function resetSavedCopyForTests(): void {
  page = null
  doubt = false
  doubters.clear()
  connection += 1
  mine = Promise.resolve(false)
  undecided = false
  watching = false
  opened = null
}
