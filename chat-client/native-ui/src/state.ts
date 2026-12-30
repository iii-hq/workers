import { batch, createEffect, createRoot, createSignal, iii, on } from '@iii-dev/native-ui'
import type { Ask, ChatEvent, Conversation, Machine, Person, Status, ThreadItem } from './api'
import { act, call, hear, heard, say } from './api'

export const [status, setStatus] = createSignal<Status | null>(null)
export const [problem, setProblem] = createSignal<string | null>(null)
export const [conversations, setConversations] = createSignal<Conversation[]>([])
export const [people, setPeople] = createSignal<Person[]>([])
export const [machines, setMachines] = createSignal<Machine[]>([])
export const [waiting, setWaiting] = createSignal<Ask[]>([])
/** The threads the person is in, the last ones answered first. */
export const [threads, setThreads] = createSignal<ThreadItem[]>([])
/** A recovery code that nobody said they saved: it stands before the chat until then, or until "later". */
export const [recovery, setRecovery] = createSignal<string | null>(null)
/** The conversation beside or over the list. */
export const [open, setOpen] = createSignal<string | null>(null)

const list = <T>(value: unknown): T[] => (Array.isArray(value) ? value.filter((v) => v && typeof v === 'object') : [])

export const conversation = (id: string | null) => conversations().find((c) => c.id === id)
export const unreadThreads = () =>
  threads().reduce((sum, t) => sum + (t.muted ? 0 : (t.message.replies?.unread ?? 0)), 0)
export const online = () => !!status()?.online
export const me = () => status()?.me

let reading = false
let again = false

/** Reads the lists, once more when something changed meanwhile. */
export async function readLists(): Promise<void> {
  if (status()?.stage !== 'ready') return
  again = true
  if (reading) return
  reading = true
  try {
    while (again) {
      again = false
      const [c, p, m, t] = await Promise.all([
        call<{ conversations: unknown }>('conversation::list'),
        call<{ people: unknown }>('person::list'),
        call<{ machines: unknown; waiting: unknown }>('machine::list'),
        call<{ threads: unknown }>('thread::list'),
      ])
      batch(() => {
        setConversations(list<Conversation>(c.conversations))
        setPeople(list<Person>(p.people))
        setMachines(list<Machine>(m.machines))
        setWaiting(list<Ask>(m.waiting))
        setThreads(list<ThreadItem>(t.threads))
        setProblem(null)
      })
    }
  } catch (error) {
    setProblem(say(error))
  } finally {
    reading = false
  }
}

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
    const now = await call<Status>('status')
    batch(() => {
      setStatus(now)
      setProblem(null)
    })
    await Promise.all([readLists(), askCode()])
  } catch (error) {
    setProblem(say(error))
  }
}

const onEvent = (event: ChatEvent) => {
  if (event.type === 'status') {
    const before = status()
    // A worker that starts again finds out in a moment where it stood: nobody is taken away from what they write.
    if (before?.stage === 'ready' && ['starting', 'connecting'].includes(event.status.stage)) {
      setStatus({ ...before, online: false })
      return
    }
    setStatus(event.status)
    if (before?.stage !== event.status.stage) void readLists()
  } else if (event.type === 'lists') void readLists()
}

let started = false

/** Listens first and reads then, so that nothing is missed in between. Once for all the pages. */
export function start() {
  if (started) return
  started = true
  hear(onEvent)
  const stop = iii.on('chat-client::on-event', {}, (event) => heard(event as unknown as ChatEvent))
  void stop.ready.then(refresh, refresh)
  createRoot(() => {
    // What was said while the app was away, or without a network, was not heard.
    createEffect(
      on(
        () => iii.env.visible && iii.env.online,
        (here) => {
          if (here) void refresh().then(() => heard({ type: 'reload', conversation: '*' }))
        },
        { defer: true },
      ),
    )
  })
}

export const openWith = (names: string[]) =>
  act(async () => {
    const made = await call<Conversation>('conversation::open-direct', { people: names })
    await readLists()
    setOpen(made.id)
  })
