/** What a person does to a computer: each says what happened, or why not. */
import { iii, type JsonObject, type MenuAction, type NodeRef } from '@iii-dev/native-ui'
import { fits } from './device'
import { type Act, FN, type Picture, type Session, why } from './model/api'
import { asks, factsOf, isSandbox, span, works } from './model/words'
import { call, change, holder, holds, iHold, load, loadSessions, nameOf, now, session } from './store'

const fail = (e: unknown) => iii.ui.toast(why(e), 'error')

/** Two taps this close are one. */
const ONCE_MS = 500
let last = { page: '', at: 0 }
/** Opens a page once, however quick the second tap was. */
export function push(page: string, params: JsonObject = {}): void {
  if (page === last.page && Date.now() - last.at < ONCE_MS) return
  last = { page, at: Date.now() }
  void iii.nav.push(page, params)
}

export async function stop(s: Session): Promise<boolean> {
  const name = nameOf(s)
  const ok = await iii.ui.confirm({
    title: `Stop ${name}?`,
    message: isSandbox(s)
      ? 'Everything on it goes away: its files, its sign-ins and the open page. Whoever is using it gets an error.'
      : 'Nothing on it closes. The app stops seeing its screen, and whoever is using it gets an error.',
    confirm: 'Stop',
    destructive: true,
  })
  if (!ok) return false
  try {
    // The wheel is the screen's: with another way to it open, it would stay taken until it ends by itself.
    const mine = session(s.session)
    if (mine && iHold(mine)) await giveBack(mine)
    const { was_running } = (await change(FN.stop, { session_id: s.session }, 60_000)) as { was_running?: unknown }
    iii.ui.toast(was_running === false ? `${name} was not open any more` : `${name} stopped`)
    await load()
    return true
  } catch (e) {
    fail(e)
    return false
  }
}

export async function rename(s: Session): Promise<void> {
  const name = await iii.ui.prompt({
    title: 'Rename',
    message: 'Empty gives it its own name back.',
    initial: s.name ?? '',
    placeholder: nameOf(s),
    confirm: 'Rename',
  })
  if (name === null) return
  try {
    await change(FN.rename, { session_id: s.session, name: name.trim() })
    await loadSessions()
  } catch (e) {
    fail(e)
  }
}

/** The bytes of a picture, for the person to send somewhere. */
async function bytesOf(picture: Picture): Promise<{ data: string; mime: string }> {
  // Parts of three bytes' multiples join as base64.
  const length = 786_432
  let data = ''
  for (let offset = 0; ; offset += length) {
    const part = (await call(FN.picture, { id: picture.id, offset, length }, 30_000)) as {
      data?: unknown
      size?: unknown
      mime?: unknown
    }
    if (typeof part.data !== 'string' || typeof part.size !== 'number') throw new Error('No picture came back.')
    data += part.data
    if (offset + length >= part.size || !part.data) return { data, mime: String(part.mime ?? 'image/png') }
  }
}

export async function share(picture: Picture | null, of: string): Promise<void> {
  if (!picture) return iii.ui.toast('There is no picture to share', 'error')
  try {
    const { data, mime } = await bytesOf(picture)
    const name = of.toLowerCase().replace(/[^a-z0-9]+/g, '-') || 'computer'
    await iii.share({ data, mime, filename: `${name}.${mime.includes('jpeg') ? 'jpg' : 'png'}` })
  } catch (e) {
    fail(e)
  }
}

export async function shareScreen(s: Session): Promise<void> {
  try {
    const { picture } = (await call(FN.look, { session_id: s.session, max_age_ms: 0 })) as {
      picture?: { id: string; width: number; height: number; timestamp: number }
    }
    await share(picture ? { ...picture, at: picture.timestamp } : null, nameOf(s))
  } catch (e) {
    fail(e)
  }
}

/** The three dots of a computer. */
export async function menu(s: Session, anchor: NodeRef | null): Promise<void> {
  const items: [MenuAction, () => unknown][] = [
    ...(s.sees
      ? ([[{ label: 'Share the picture', icon: 'share-2' }, () => shareScreen(s)]] as [MenuAction, () => unknown][])
      : []),
    [{ label: 'Rename', icon: 'pencil' }, () => rename(s)],
    ...(s.reads
      ? ([
          [
            { label: asks(s) || works(s) ? 'See its task' : 'Give it a task', icon: 'list-checks' },
            () => push('task', { session: s.session }),
          ],
        ] as [MenuAction, () => unknown][])
      : []),
    ...(s.resizable && iHold(s)
      ? ([
          [
            { label: 'Fit it to this screen', icon: 'scaling', checked: fits() },
            () => (fits() ? ownShape(s) : fits.set(true)),
          ],
        ] as [MenuAction, () => unknown][])
      : []),
    [{ label: 'What it did', icon: 'history' }, () => push('did', { computer: s.computer })],
    [{ label: 'Stop', icon: 'circle-stop', destructive: true }, () => stop(s)],
  ]
  const picked = await iii.ui.actionMenu(anchor, {
    title: nameOf(s),
    subtitle: factsOf(s),
    actions: items.map(([action]) => action),
  })
  await items[picked]?.[1]()
}

/** The computer goes back to its own shape, and keeps it whenever it is driven from here. */
async function ownShape(s: Session): Promise<void> {
  // First: the picture asks for its own shape no more.
  fits.set(false)
  try {
    await call(FN.resize, { session_id: s.session, holder: await holder.ready() })
  } catch (e) {
    fail(e)
  }
}

/** Opens the chat an act was made for. */
export async function openChat(act: Act): Promise<void> {
  if (act.conversation && !(await iii.chat.open(act.conversation.id))) {
    iii.ui.toast('That conversation is not here any more')
  }
}

// ── The wheel ───────────────────────────────────────────────────────────────

let asking = false
/**
 * Whether the person means it, when something else has the wheel: it goes from
 * it. The worker lets no conversation hold it, but can't tell another phone
 * from a program on the machine: the page doesn't say that it is somebody.
 */
export async function mayTake(s: Session): Promise<boolean> {
  if (!holds(s) || iHold(s)) return true
  // It is being asked already.
  if (asking) return false
  asking = true
  return iii.ui
    .confirm({
      title: `Take control of ${nameOf(s)}?`,
      message: `Something else has been in control for ${span(now() - (s.hold?.since ?? now()))}: another phone or window, or a program. Its clicks stop reaching the computer.`,
      confirm: 'Take control',
    })
    .finally(() => {
      asking = false
    })
}

/** Asked for this long, and again before it ends: whoever goes away leaves it. */
const HOLD_S = 30

/**
 * Takes the wheel, or with `renew` goes on with it while it is still this
 * device's. False: it is not. `null`: nobody answered.
 */
export async function askWheel(s: Session, renew: boolean): Promise<boolean | null> {
  try {
    const { hold } = (await change(FN.hold, {
      session_id: s.session,
      seconds: HOLD_S,
      holder: await holder.ready(),
      ...(renew ? { renew } : {}),
    })) as { hold?: { yours?: unknown } }
    const mine = hold?.yours === true
    if (mine !== iHold(s)) await loadSessions()
    return mine
  } catch (e) {
    // Renewing goes on by itself: its next try says it, or the wheel is lost.
    if (!renew) fail(e)
    return null
  }
}

export async function giveBack(s: Session): Promise<void> {
  try {
    await change(FN.hold, { session_id: s.session, seconds: 0, holder: await holder.ready() })
  } catch {
    // It ends by itself.
  }
  await loadSessions()
}
