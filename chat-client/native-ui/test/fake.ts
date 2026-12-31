/** A chat-client worker with two people, for the pages to talk to. */
import { createTestHost, HostError } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import type {
  Ask,
  ChatEvent,
  Conversation,
  Day,
  Found,
  Linked,
  Machine,
  Message,
  Person,
  Section,
  Status,
  ThreadItem,
} from '../../ui/src/api'

const ana = { name: 'ana', display_name: 'Ana' }
const bia = { name: 'bia', display_name: 'Bia' }

export function message(id: string, seq: number, text: string, more: Partial<Message> = {}): Message {
  return {
    id,
    conversation: 'general',
    seq,
    person: bia,
    mine: more.person?.name === 'ana',
    at: 1_798_000_000_000 + seq * 1000,
    text,
    thread: null,
    files: [],
    mentions_me: false,
    agent: false,
    edited: false,
    deleted: false,
    happened: null,
    reactions: [],
    replies: null,
    sending: null,
    error: null,
    outbox_id: null,
    doubt: null,
    also: false,
    me: false,
    previews: [],
    forward: null,
    app: null,
    pinned: null,
    saved: false,
    reminder: null,
    ...more,
  }
}

function talk(id: string, kind: Conversation['kind'], title: string, more: Partial<Conversation> = {}): Conversation {
  return {
    id,
    kind,
    title,
    topic: '',
    people: [ana, bia],
    member: true,
    main: id === 'general',
    archived: false,
    muted: false,
    unread: 0,
    mentions: 0,
    last: null,
    at: 1_798_000_000_000,
    seen: 0,
    locked: 0,
    blocked: null,
    starred: false,
    section: null,
    level: null,
    bookmarks: [],
    pins: 0,
    draft: false,
    ...more,
  }
}

export const person = (of: { name: string; display_name: string }, more: Partial<Person> = {}): Person => ({
  ...of,
  avatar_url: null,
  me: of.name === 'ana',
  admin: false,
  active: true,
  in_chat: true,
  key_changed: false,
  verified: false,
  active_now: false,
  status: null,
  title: null,
  zone: null,
  paused: false,
  ...more,
})

export function world() {
  const status: Status = {
    stage: 'ready',
    online: true,
    error: null,
    team: { id: 'team:1', name: 'ana', host: 'server' },
    teams: [],
    me: ana,
    machine: "Ana's Mac",
    pairing_code: null,
    max_file_bytes: 1000,
    code_not_kept: false,
    locked: null,
    can: { pins: true, bookmarks: true, emoji: true, people: true },
  }
  return {
    status,
    conversations: [
      talk('general', 'open', 'general', { unread: 2, mentions: 1, seen: 1 }),
      talk('secret', 'private', 'secret'),
      talk('news', 'open', 'news', { member: false }),
      talk('dm', 'direct', 'Bia'),
    ],
    sections: [] as Section[],
    people: [person(ana), person(bia)] as Person[],
    machines: [{ id: 'm1', name: "Ana's Mac", this: true, recovery: false, added_at: 0, new: false }] as Machine[],
    waiting: [] as Ask[],
    threads: [] as ThreadItem[],
    /** The recovery code the worker still has in memory. */
    code: null as string | null,
    messages: [
      message('a', 1, 'first'),
      message('b', 2, 'line one\nline two'),
      message('c', 3, 'mine', { person: ana }),
    ] as Message[],
    /** What the app called, without the reading. */
    done: [] as [string, Record<string, unknown>][],
    threadSeen: 0,
    /** How often the conversations were read, and the people. */
    listed: 0,
    peopled: 0,
    /** Where this person's account leads. */
    found: { teams: [], opened: 0, sign_in: false } as Found,
    /** The team's link, on a team that takes accounts. */
    link: 'http://localhost:3113/#/team' as string | null,
    /** The days as the worker names them, for the lines between messages. Without any there are none. */
    days: [] as Day[],
    /** Where links lead, by the id in them. Any other is not in the chat. */
    links: {} as Record<string, Partial<Linked>>,
    /** Where a message that is passed on does not get to. */
    unsent: [] as { to: string; error: string }[],
    /** Functions that fail, with what they say. */
    failing: {} as Record<string, string>,
  }
}

export type World = ReturnType<typeof world>

/** A link to a message, as `message::link` makes it. */
export const linkOf = (message: string) =>
  `http://localhost:3113/#/worker/chat-client/chat-client?context=${encodeURIComponent(JSON.stringify({ message }))}`

export async function open(w: World, ui: Record<string, unknown> = {}) {
  const does = (name: string, answer: (p: any) => unknown = () => ({ ok: true })) =>
    [
      `chat-client::${name}`,
      (p: Record<string, unknown>) => {
        w.done.push([name, p])
        if (w.failing[name]) throw new HostError('SOME_CODE', `SOME_CODE: ${w.failing[name]}`)
        return answer(p)
      },
    ] as const
  const reads = (name: string, answer: (p: any) => unknown) => [`chat-client::${name}`, answer] as const
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'chat-client',
    now: 1_798_000_100_000,
    ui: ui as never,
    calls: Object.fromEntries([
      reads('status', () => {
        if (w.failing.status) throw new HostError('function_not_found', w.failing.status)
        return w.status
      }),
      reads('conversation::list', () => {
        if (w.failing['conversation::list']) throw new HostError('SOME_CODE', w.failing['conversation::list'])
        w.listed += 1
        return { conversations: w.conversations, sections: w.sections }
      }),
      reads('person::list', () => {
        w.peopled += 1
        return { people: w.people }
      }),
      reads('machine::list', () => ({ machines: w.machines, waiting: w.waiting })),
      reads('thread::list', () => ({ threads: w.threads })),
      reads('recovery::pending', () => ({ recovery_code: w.code })),
      reads('message::list', (p) => {
        const all = w.messages.filter((m) => m.conversation === p.conversation && (!m.thread || m.also))
        const at = p.around ? all.findIndex((m) => m.id === p.around) : -1
        const end =
          at >= 0 ? at + Math.ceil(p.limit / 2) : p.before ? all.findIndex((m) => m.seq >= p.before) : all.length
        const from = Math.max(0, end - p.limit)
        return { messages: all.slice(from, end), more_before: from > 0, more_after: end < all.length }
      }),
      reads('thread::get', (p) => ({
        message: w.messages.find((m) => m.id === p.message) ?? null,
        replies: w.messages.filter((m) => m.thread === p.message),
        seen: w.threadSeen,
      })),
      reads('message::search', (p) => ({
        hits: w.messages
          .filter((m) => m.text.includes(p.query))
          .map((m) => ({ message: m, title: 'general', kind: 'open' })),
      })),
      reads('person::safety', () => ({ number: '11111 22222', verified: false, key_changed: false })),
      reads('file::part', ({ offset, length }) => {
        const all = Buffer.alloc(3000, 1)
        return { data: all.subarray(offset, offset + length).toString('base64'), size: all.length, mime: 'image/png' }
      }),
      reads('when::days', () => ({ days: w.days })),
      reads('message::link', (p) => {
        const id = p.message ?? p.conversation
        const to = w.links[id]
        if (!to) throw new HostError('NOT_FOUND', 'NOT_FOUND: This message is not in your chat.')
        return { link: linkOf(id), conversation: 'general', title: '#general', kind: 'open', message: null, ...to }
      }),
      reads('message::quote', (p) => ({ text: `> ${p.message}\n${linkOf(p.message)}\n\n` })),
      reads('conversation::pins', (p) => {
        if (w.failing['conversation::pins']) throw new HostError('SOME_CODE', w.failing['conversation::pins'])
        return { messages: w.messages.filter((m) => m.conversation === p.conversation && m.pinned) }
      }),
      does('message::pin'),
      does('message::forward', () => ({ sent: [], failed: w.unsent })),
      does('conversation::read'),
      does('thread::read'),
      does('machine::seen'),
      does('team::leave'),
      does('recovery::kept', () => {
        w.status = { ...w.status, code_not_kept: false }
        return { ok: true }
      }),
      does('conversation::join'),
      does('conversation::mute'),
      does('conversation::leave'),
      does('conversation::create', (p) => {
        const made = talk('made', p.private ? 'private' : 'open', p.name)
        w.conversations.push(made)
        return made
      }),
      does('conversation::open-direct', () => w.conversations.find((c) => c.id === 'dm')),
      does('message::send'),
      does('message::edit'),
      does('message::react'),
      does('message::delete'),
      does('message::retry'),
      does('message::discard'),
      does('machine::approve', () => {
        w.waiting = []
        return { ok: true }
      }),
      does('machine::dismiss'),
      does('machine::remove'),
      does('person::verify'),
      does('person::trust'),
      does('typing'),
      does('team::join', () => {
        w.status = { ...w.status, stage: 'new_person' }
        return w.status
      }),
      does('team::use'),
      does('team::find', () => w.found),
      reads('team::link', () => ({ link: w.link })),
      does('setup::create', () => {
        w.status = { ...w.status, stage: 'ready' }
        return { recovery_code: 'ABCD-EFGH' }
      }),
      does('setup::recover'),
      does('setup::ask-again'),
      does('setup::come-back'),
    ]) as never,
  })
  await host.mount('root')
  await host.tick(20)
  const say = async (event: ChatEvent) => {
    await host.emitObserved('chat-client::on-event', event as never)
    await host.tick(20)
  }
  const did = (name: string) => w.done.filter(([n]) => n === name).map(([, p]) => p)
  return { host, say, did }
}
