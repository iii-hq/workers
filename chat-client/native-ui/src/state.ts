import { batch, createEffect, createRoot, createSignal, iii, on } from '@iii-dev/native-ui'
import { act, call, hear, heard, say } from './api'
import type { Ask, ChatEvent, Conversation, Machine, Person, Status } from './api'

export const [status, setStatus] = createSignal<Status | null>(null)
export const [problem, setProblem] = createSignal<string | null>(null)
export const [conversations, setConversations] = createSignal<Conversation[]>([])
export const [people, setPeople] = createSignal<Person[]>([])
export const [machines, setMachines] = createSignal<Machine[]>([])
export const [waiting, setWaiting] = createSignal<Ask[]>([])
/** A recovery code that was just made. It is shown once, so it outlives the page that asked for it. */
export const [recovery, setRecovery] = createSignal<string | null>(null)
/** The conversation beside or over the list. */
export const [open, setOpen] = createSignal<string | null>(null)

const list = <T>(value: unknown): T[] => (Array.isArray(value) ? value.filter((v) => v && typeof v === 'object') : [])

export const conversation = (id: string | null) => conversations().find((c) => c.id === id)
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
      const [c, p, m] = await Promise.all([
        call<{ conversations: unknown }>('conversation::list'),
        call<{ people: unknown }>('person::list'),
        call<{ machines: unknown; waiting: unknown }>('machine::list'),
      ])
      batch(() => {
        setConversations(list<Conversation>(c.conversations))
        setPeople(list<Person>(p.people))
        setMachines(list<Machine>(m.machines))
        setWaiting(list<Ask>(m.waiting))
        setProblem(null)
      })
    }
  } catch (error) {
    setProblem(say(error))
  } finally {
    reading = false
  }
}

export async function refresh(): Promise<void> {
  try {
    const now = await call<Status>('status')
    batch(() => {
      setStatus(now)
      setProblem(null)
    })
    await readLists()
  } catch (error) {
    setProblem(say(error))
  }
}

const onEvent = (event: ChatEvent) => {
  if (event.type === 'status') {
    const before = status()?.stage
    setStatus(event.status)
    if (before !== event.status.stage) void readLists()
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
