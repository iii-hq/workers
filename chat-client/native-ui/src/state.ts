import { batch, createEffect, createRoot, createSignal, iii, on, onCleanup } from '@iii-dev/native-ui'
import { paint } from '../../ui/src/hue'
import { lastWins, oneAtATime } from '../../ui/src/reads'
import type { Ask, ChatEvent, Conversation, Level, Machine, Person, Section, Status, ThreadItem } from './api'
import { act, call, hear, heard, inside, inTheList, onlyLooks, say, silent, touches } from './api'
import { forgetFiles } from './attached'
import { setPainted } from './face'
import { readListOptions } from './list-options'
import { readPrefs, showPrefs, used } from './own'
import { tellReminders } from './reminded'
import { forgetAdded, readAdded } from './things'
import { drafts, forgetWriting, readWriting } from './writing'

export const [status, setStatus] = createSignal<Status | null>(null)
export const [problem, setProblem] = createSignal<string | null>(null)
export const [conversations, setConversations] = createSignal<Conversation[]>([])
/** The parts that the person made of their list. */
export const [sections, setSections] = createSignal<Section[]>([])
/** Whether the list was read once: before that it is not empty, it is on its way. */
export const [read, setRead] = createSignal(false)
/** What a conversation without a choice of its own does. */
export const [usual, setUsual] = createSignal<Level>('mentions')
export const [people, setPeople] = createSignal<Person[]>([])
export const [machines, setMachines] = createSignal<Machine[]>([])
export const [waiting, setWaiting] = createSignal<Ask[]>([])
/** The threads the person is in, the last ones answered first. */
export const [threads, setThreads] = createSignal<ThreadItem[]>([])
/** How much is new in Activity, up to 100, and how many reminders are due. */
export const [activity, setActivity] = createSignal(0)
export const [due, setDue] = createSignal(0)
/** A recovery code that nobody said they saved: it stands before the chat until then, or until "later". */
export const [recovery, setRecovery] = createSignal<string | null>(null)
/** The conversation beside or over the list. */
export const [open, setOpen] = createSignal<string | null>(null)
/** A thread stands beside the open conversation. */
export const [aside, setAside] = createSignal(false)
/** The message that the conversation is opened at. The conversation takes it, once. */
export const [shown, setShown] = createSignal<{ conversation: string; message: string } | null>(null)

const list = <T>(value: unknown): T[] => (Array.isArray(value) ? value.filter((v) => v && typeof v === 'object') : [])

export const conversation = (id: string | null) => conversations().find((c) => c.id === id)
export const unreadThreads = () =>
  threads().reduce((sum, t) => sum + (t.muted ? 0 : (t.message.replies?.unread ?? 0)), 0)
export const unreadTalks = () => conversations().filter((c) => c.member && !c.muted && c.unread > 0).length
export const online = () => !!status()?.online && !silent()
export const me = () => status()?.me
/** This machine was not let in yet: it shows the open channels, and nothing is written from it. */
export const outside = () => onlyLooks(status())

/** Another number for each team: what was asked of the one before is not shown on the next. */
let turn = 0

/** Where the worker stands now. Of another team, or once this machine was turned away, nothing of before stays. */
function stand(next: Status) {
  const before = status()
  // A worker that starts again finds out in a moment where it stood: nobody is taken away from what they write.
  if (before && inside(before) && ['starting', 'connecting'].includes(next.stage)) {
    setStatus({ ...before, online: false })
    return
  }
  batch(() => {
    if (before?.team && (before.team.id !== next.team?.id || next.stage === 'refused')) {
      turn += 1
      setOpen(null)
      setConversations([])
      setSections([])
      setRead(false)
      setPeople([])
      showPrefs(null)
      setMachines([])
      setWaiting([])
      setThreads([])
      setActivity(0)
      setDue(0)
      forgetWriting()
      forgetFiles()
      forgetAdded()
    }
    setStatus(next)
    setProblem(null)
  })
  void readAdded()
}

/** Shows what was read, unless the team is another by then. */
async function show(read: () => Promise<() => void>): Promise<void> {
  if (!inside(status())) return
  const asked = turn
  try {
    const set = await read()
    if (asked !== turn) return
    batch(() => {
      set()
      setProblem(null)
    })
  } catch (error) {
    if (asked === turn) setProblem(say(error))
  }
}

const listed = lastWins(() =>
  call<{ conversations: unknown; sections: unknown; level?: Level; activity?: number; due?: number }>(
    'conversation::list',
  ),
)

function showListed(found: Awaited<ReturnType<typeof listed>>) {
  if (!found) return
  setConversations(list<Conversation>(found.conversations))
  setSections(list<Section>(found.sections))
  setUsual(found.level ?? 'mentions')
  setActivity(found.activity ?? 0)
  setDue(found.due ?? 0)
  setRead(true)
}

/** Reads the lists, once more when something changed meanwhile. */
export const readLists = oneAtATime(() =>
  show(async () => {
    const [c, p, m, t] = await Promise.all([
      listed(),
      call<{ people: unknown }>('person::list'),
      call<{ machines: unknown; waiting: unknown }>('machine::list'),
      call<{ threads: unknown }>('thread::list'),
    ])
    return () => {
      showListed(c)
      const team = list<Person>(p.people)
      if (paint(team)) setPainted((n) => n + 1)
      setPeople(team)
      setMachines(list<Machine>(m.machines))
      setWaiting(list<Ask>(m.waiting))
      setThreads(list<ThreadItem>(t.threads))
    }
  }),
)

/** Only what the person changes of their own list. */
const readConversations = oneAtATime(() =>
  show(async () => {
    const found = await listed()
    return () => showListed(found)
  }),
)

let postponed = false

/** A code that was shown and not confirmed is shown again, as long as the worker still has it. */
async function askCode(): Promise<void> {
  if (status()?.stage !== 'ready' || !status()?.code_not_kept || recovery() || postponed) return
  try {
    const { recovery_code } = await call<{ recovery_code: string | null }>('recovery::pending')
    if (recovery_code && !postponed) setRecovery(recovery_code)
  } catch {
    // The list says that it was not saved.
  }
}

export const postponeRecovery = () => {
  postponed = true
  setRecovery(null)
}

export const keptRecovery = () =>
  act(async () => {
    await call('recovery::kept')
    setRecovery(null)
    await refresh()
  })

export async function refresh(): Promise<void> {
  try {
    stand(await call<Status>('status'))
    if (inside(status())) void readPrefs().catch(() => {})
    used()
    await Promise.all([readLists(), askCode(), readWriting()])
  } catch (error) {
    setProblem(say(error))
  }
}

const onEvent = (event: ChatEvent) => {
  if (event.type === 'status') {
    const before = status()
    stand(event.status)
    const now = status()
    const other = before?.team?.id !== now?.team?.id || before?.stage !== now?.stage
    if (other || before?.locked !== now?.locked) void readLists()
    if (other) void readWriting()
  } else if (event.type === 'lists') void readLists()
  else if (event.type === 'personal') {
    if (inTheList(event.keys)) void readConversations()
    if (touches(event.keys, 'prefs')) void readPrefs().catch(() => {})
  } else if (event.type === 'people') {
    // They stand where they stood: no list is read again for who is active now.
    const now = new Map(list<Person>(event.people).map((p) => [p.name, p]))
    setPeople((all) => all.map((p) => now.get(p.name) ?? p))
  }
  // It is due now, though nothing was changed.
  else if (event.type === 'reminded') void readConversations()
}

const AGAIN = 5_000
let started = false

/** Listens first and reads then, so that nothing is missed in between. Once for all the pages. */
export function start() {
  if (started) return
  started = true
  hear(onEvent)
  void readListOptions()
  tellReminders()
  const stop = iii.on('chat-client::on-event', {}, (event) => heard(event as unknown as ChatEvent))
  void stop.ready.then(refresh, refresh)
  createRoot(() => {
    // What was said while the app was away, or without a network, was not heard.
    createEffect(
      on(
        () => iii.env.visible && iii.env.online,
        (here) => {
          if (here) void refresh().then(() => heard({ type: 'reload', conversation: '*' }))
          // The app may be closed next.
          else drafts.saveAll()
        },
        { defer: true },
      ),
    )
    createEffect(on(open, used, { defer: true }))
    // A worker that starts again may have nothing to tell: it is asked until it answers.
    createEffect((was: boolean) => {
      const now = !!silent()
      if (was && !now) heard({ type: 'reload', conversation: '*' })
      if (now) {
        const again = setInterval(() => iii.env.visible && void refresh(), AGAIN)
        onCleanup(() => clearInterval(again))
      }
      return now
    }, false)
  })
}

export const openWith = (names: string[]) =>
  act(async () => {
    const made = await call<Conversation>('conversation::open-direct', { people: names })
    await readLists()
    setOpen(made.id)
  }, 'open-with')

const HOW = [
  'Join our team chat:',
  '1. Sign in to iii cloud in the iii app, or in the ADE.',
  '2. Install Team chat there (the chat-client worker) and open it.',
  '3. Choose our team and tap Join.',
]

/** Hands over how to come onto the team. Whoever has an account that it lets in needs no invite. */
export const invitePeople = () =>
  act(async () => {
    const { link } = await call<{ link: string | null }>('team::link')
    if (!link) iii.ui.toast('This team takes invites only. An admin makes them in Team chat, in the ADE.')
    else
      await iii.share({
        title: 'Team chat',
        text: [...HOW, '', `On a computer with the ADE this link opens it, too: ${link}`].join('\n'),
      })
  })
