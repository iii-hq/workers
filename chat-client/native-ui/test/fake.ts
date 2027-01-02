/** A chat-client worker with two people, for the pages to talk to. */
import { createTestHost, HostError } from '@iii-dev/native-ui/testing'
import { expect, inject, onTestFinished } from 'vitest'
import type {
  AboutPerson,
  Ask,
  Channel,
  ChatEvent,
  Command,
  Conversation,
  Day,
  DraftItem,
  Found,
  Held,
  Linked,
  Machine,
  Message,
  Person,
  Prefs,
  Ran,
  Scheduled,
  Section,
  Status,
  TeamEmoji,
  ThingKind,
  ThreadItem,
} from '../../ui/src/api'

/** What the app draws in this run: see vitest.config.ts. */
const APP = Number(process.env.APP_CATALOG)
export const draws13 = APP >= 13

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
    said: text,
    ask: null,
    things: [],
    voice: null,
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

export function talk(
  id: string,
  kind: Conversation['kind'],
  title: string,
  more: Partial<Conversation> = {},
): Conversation {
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
    bookmarks_refused: null,
    pins: 0,
    draft: false,
    created_by: bia,
    created_at: 1_797_000_000_000,
    ...more,
  }
}

/** A channel as browsing finds it. */
export const channel = (name: string, more: Partial<Channel> = {}): Channel => ({
  id: name,
  name,
  kind: 'open',
  topic: '',
  people: 2,
  at: 1_798_000_000_000,
  joined: false,
  archived: false,
  ...more,
})

export const person = (of: { name: string; display_name: string }, more: Partial<Person> = {}): Person => ({
  ...of,
  avatar_url: null,
  me: of.name === 'ana',
  admin: false,
  joined_at: null,
  active: true,
  in_chat: true,
  key_changed: false,
  verified: false,
  active_now: false,
  status: null,
  title: null,
  zone: null,
  paused: false,
  paused_until: null,
  ...more,
})

/** Answers `actionMenu` with the action of this name, whatever its place. */
export const pick = (...labels: string[]) => {
  const left = [...labels]
  return (menu: { actions: { label: string }[] }) => {
    const label = left.shift()
    return label === undefined ? -1 : menu.actions.findIndex((a) => a.label === label)
  }
}

export const command = (name: string, shown: string, about: string, least: number, here = true): Command => ({
  name,
  shown,
  about,
  least,
  here,
})

export const teamEmoji = (name: string): TeamEmoji => ({
  name,
  file: { id: `file-${name}`, name: `${name}.png`, mime: 'image/png', size: 100, width: 128, height: 128 },
  person: bia,
  mine: false,
  can_remove: false,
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
    can: { pins: true, bookmarks: true, emoji: true, people: true, things: false, voice: false, agents: false },
  }
  return {
    status,
    conversations: [
      talk('general', 'open', 'general', { unread: 2, mentions: 1, seen: 1 }),
      talk('secret', 'private', 'secret'),
      talk('news', 'open', 'news', { member: false }),
      talk('dm', 'direct', 'Bia', { last: { person: bia, mine: false, text: 'hi', at: 1_798_000_000_000 } }),
    ],
    sections: [] as Section[],
    /** What browsing finds, whatever is asked. */
    channels: [] as Channel[],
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
    drafts: [] as DraftItem[],
    scheduled: [] as Scheduled[],
    emoji: [] as TeamEmoji[],
    sent: [] as Message[],
    commands: [
      command('me', '/me', 'Say what you do, in one line in italics', 1),
      command('msg', '/msg @ana', 'Write to one person', 1),
      command('mute', '/mute', 'No notices from this conversation', 0),
      command('leave', '/leave', 'Leave this channel', 0),
    ],
    /** What comes of a command. */
    ran: { say: null, open: null, message: null, leave: false } as Ran,
    /** How often the conversations were read, and the people. */
    listed: 0,
    peopled: 0,
    prefs: {
      level: 'mentions',
      keywords: [],
      quiet: null,
      paused_until: null,
      away: false,
      sound: true,
      previews: true,
      sort: null,
      unread_only: false,
    } as Prefs,
    /** What a message is once it was sent. */
    sends: null as Message | null,
    /** The person scrolled up in the messages. */
    scrolled: false,
    /** What the worker says of somebody in words. */
    about: { there: null, status_until: null, paused_until: null } as AboutPerson,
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
    /** What agents wrote for this person to send. */
    held: [] as Held[],
    /** What of the other workers a message can show. */
    kinds: [] as ThingKind[],
    /** The person lets the app hear them. */
    mayHear: true,
    /** Functions that fail, with what they say. */
    failing: {} as Record<string, string>,
    code_of_failing: 'SOME_CODE',
  }
}

/** The moments that the worker would say, on a clock that stands still. */
const TOMORROW = { at: 1_798_100_000_000, local: '2026-12-24T09:00', words: 'tomorrow at 9:00' }

export type World = ReturnType<typeof world>

/** A link to a message, as `message::link` makes it. */
export const linkOf = (message: string) =>
  `http://localhost:3113/#/worker/chat-client/chat-client?context=${encodeURIComponent(JSON.stringify({ message }))}`

/** `more`: functions of a test, also in place of one that is here. `storage`: what the app kept on this device.
 * `catalog`: that of an older app. */
export async function open(
  w: World,
  ui: Record<string, unknown> = {},
  more: Record<string, (p: any) => unknown> = {},
  storage: Record<string, unknown> = {},
  catalog?: number,
) {
  const does = (name: string, answer: (p: any) => unknown = () => ({ ok: true })) =>
    [
      `chat-client::${name}`,
      (p: Record<string, unknown>) => {
        w.done.push([name, p])
        if (w.failing[name]) throw new HostError(w.code_of_failing, `${w.code_of_failing}: ${w.failing[name]}`)
        return answer(p)
      },
    ] as const
  const reads = (name: string, answer: (p: any) => unknown) => [`chat-client::${name}`, answer] as const
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'chat-client',
    now: 1_798_000_100_000,
    ui: ui as never,
    storage: storage as never,
    micAllowed: w.mayHear,
    catalog: catalog ?? APP,
    calls: Object.fromEntries([
      reads('status', () => {
        if (w.failing.status) throw new HostError('function_not_found', w.failing.status)
        return w.status
      }),
      reads('conversation::list', () => {
        if (w.failing['conversation::list']) throw new HostError('SOME_CODE', w.failing['conversation::list'])
        w.listed += 1
        return { conversations: w.conversations, sections: w.sections, level: 'mentions' }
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
        if (p.after) {
          const later = all.filter((m) => m.seq > p.after)
          return { messages: later.slice(0, p.limit), more_before: true, more_after: later.length > p.limit }
        }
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
        next: null,
        total: null,
        filters: [],
        incomplete: false,
      })),
      reads('file::list', () => ({ files: [], next: null, total: 0 })),
      reads('emoji::list', () => ({ emoji: w.emoji })),
      reads('draft::list', () => ({ drafts: w.drafts })),
      does('draft::set', (p) => {
        const isThere = (d: DraftItem) => (d.thread ?? d.conversation) === (p.thread ?? p.conversation)
        const there = w.drafts.find(isThere)?.text ?? ''
        if (!p.text.trim() && p.was !== undefined && p.was !== there) return { text: there }
        w.drafts = w.drafts.filter((d) => !isThere(d))
        const of = w.conversations.find((c) => c.id === p.conversation)
        if (p.text && of)
          w.drafts.unshift({ ...p, thread: p.thread ?? null, title: of.title, kind: of.kind, at: 1_798_000_100_000 })
        return { text: p.text }
      }),
      reads('schedule::list', () => ({ scheduled: w.scheduled })),
      does('schedule::add'),
      does('schedule::change', () => ({ scheduled: null })),
      does('schedule::remove'),
      reads('command::list', () => ({ commands: w.commands })),
      does('command::run', () => w.ran),
      reads('message::sent', ({ before }) => {
        const all = w.sent.filter((m) => !before || m.at < before).reverse()
        return {
          hits: all.slice(0, 2).map((m) => ({ message: m, title: 'general', kind: 'open' })),
          more: all.length > 2,
        }
      }),
      reads('person::safety', () => ({ number: '11111 22222', verified: false, key_changed: false })),
      reads('file::part', ({ offset, length }) => {
        const all = Buffer.alloc(3000, 1)
        return { data: all.subarray(offset, offset + length).toString('base64'), size: all.length, mime: 'image/png' }
      }),
      reads('prefs::get', () => w.prefs),
      does('prefs::set', (p) => {
        w.prefs = { ...w.prefs, ...p, paused_until: (p.paused_until ?? w.prefs.paused_until) || null }
        return w.prefs
      }),
      reads('person::get', () => w.about),
      does('presence::set'),
      does('person::set-status'),
      does('person::set-profile'),
      reads('when::choices', ({ purpose }) => ({
        choices:
          purpose === 'send'
            ? [{ label: 'Tomorrow at 9:00', moment: TOMORROW }]
            : [
                { label: '1 hour', moment: { at: 3_600, local: '2026-12-31T15:20', words: 'today at 15:20' } },
                { label: '30 minutes', moment: { at: 1_800, local: '2026-12-31T14:50', words: 'today at 14:50' } },
                { label: 'Today', moment: { at: 7_200, local: '2027-01-01T00:00', words: 'tomorrow at 0:00' } },
                ...(purpose === 'status' ? [{ label: "Don't clear", moment: null }] : []),
              ],
        start: { at: 9_000, local: '2027-01-01T09:00', words: 'tomorrow at 9:00' },
        soonest: { at: 1, local: '2026-12-31T14:25', words: 'today at 14:25' },
      })),
      reads('when::read', ({ local }) => ({ at: 9_000, local, words: 'tomorrow at 9:00', passed: false })),
      reads('when::days', () => ({ days: w.days })),
      reads('message::link', (p) => {
        const id = p.message ?? p.conversation
        const to = w.links[id]
        if (!to) throw new HostError('NOT_FOUND', 'NOT_FOUND: This message is not in your chat.')
        return { link: linkOf(id), conversation: 'general', title: '#general', kind: 'open', message: null, ...to }
      }),
      reads('message::quote', (p) => ({ text: `> ${p.message}\n${linkOf(p.message)}\n\n` })),
      reads('held::list', (p) => ({
        held: w.held.filter((h) => h.conversation === p.conversation && h.thread === (p.thread ?? null)),
      })),
      reads('thing::kinds', () => ({ kinds: w.kinds })),
      reads('conversation::pins', (p) => {
        if (w.failing['conversation::pins']) throw new HostError('SOME_CODE', w.failing['conversation::pins'])
        return { messages: w.messages.filter((m) => m.conversation === p.conversation && m.pinned) }
      }),
      does('message::pin'),
      does('message::forward', (p) => ({
        sent: (p.to as string[])
          .filter((to) => !w.unsent.some((f) => f.to === to))
          .map((to) => ({ to, conversation: to })),
        failed: w.unsent,
      })),
      does('conversation::read'),
      does('thread::read'),
      does('machine::seen'),
      does('team::leave'),
      does('recovery::kept', () => {
        w.status = { ...w.status, code_not_kept: false }
        return { ok: true }
      }),
      does('conversation::browse', (p) => ({
        channels: w.channels.filter((c) => c.name.includes(p.query)),
        more: false,
      })),
      does('conversation::star'),
      does('conversation::notify'),
      does('conversation::update'),
      does('conversation::remove'),
      does('conversation::bookmarks'),
      does('section::set', () => ({ id: 's9', sections: w.sections })),
      does('section::remove'),
      does('preview::get', (p) => ({ title: `The page at ${p.url}` })),
      does('conversation::join'),
      does('conversation::mute'),
      does('conversation::leave'),
      does('conversation::create', (p) => {
        const made = talk('made', p.private ? 'private' : 'open', p.name)
        w.conversations.push(made)
        return made
      }),
      does('conversation::open-direct', () => w.conversations.find((c) => c.id === 'dm')),
      does('message::send', () => ({ message: w.sends ?? w.messages[w.messages.length - 1] })),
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
      ...Object.entries(more).map(([name, answer]) => does(name, answer)),
    ]) as never,
  })
  // What the app says went wrong in the page itself: it draws on, with what it had.
  onTestFinished(() => expect(host.logs.filter((l) => l.level === 'error')).toEqual([]))
  await host.mount('root')
  await host.tick(20)
  // The rows that only the app counts, to know that the end is in view.
  const isSeen = (key: unknown) => !String(key).startsWith('end ')
  const [keys, items] = [host.keys.bind(host), host.items.bind(host)]
  host.keys = (target) => keys(target).filter(isSeen)
  host.items = (target) => items(target).filter((item) => isSeen((item as { key?: unknown }).key))
  /** The last row of the list came into view, as when somebody scrolls there. */
  const atEnd = async () => {
    for (const list of ['messages', 'replies']) if (host.findAll(list).length > 0) await host.emit(list, 'endReached')
    await host.tick(20)
  }
  const say = async (event: ChatEvent) => {
    await host.emitObserved('chat-client::on-event', event as never)
    await host.tick(20)
    // A list that is at its end follows.
    if (!w.scrolled) await atEnd()
  }
  const did = (name: string) => w.done.filter(([n]) => n === name).map(([, p]) => p)
  return { host, say, did, atEnd, allKeys: keys }
}
