import type { HostFile, IconName, MarkdownImages, Tone } from '@iii-dev/native-ui'
import { follows } from '../../ui/src/order'
import { changeOf } from '../../ui/src/telling'
import type { Day, Message, Person, PersonRef, TeamEmoji } from './api'
import { isToday } from './days'
import { literal, withLinks } from './links'
import { named, withNames } from './names'
import { firstName } from './parts'

/** A reaction, drawn as a chip: `on` is false for the places a message has no reaction for. */
export interface Reaction {
  on: boolean
  text: string
  mine: boolean
}

export interface Attached {
  on: boolean
  name: string
  size: string
  icon: IconName
}

/** What a page behind a link says of itself. */
export interface Card {
  on: boolean
  site: string
  title: string
  text: string
  picture: HostFile | null
  hasPicture: boolean
  /** The person can take it away. */
  mine: boolean
}

/** What was passed on, as it was said there. */
export interface Passed {
  on: boolean
  name: string
  from: string
  at: number
  text: string
  images: MarkdownImages
  hasText: boolean
}

/**
 * What a message shows, computed here: the app only draws it. A row of a List is drawn from one template, with no
 * loop in it, so what a message has several of (files, reactions, who answered) has a fixed number of places.
 */
export interface Row {
  key: string
  /** 0: a message with its author, 1: one more of the same person, 2: something that happened or that they do, 3: a line. */
  kind: 0 | 1 | 2 | 3
  name: string
  /** The emoji of their status. */
  status: string
  hasStatus: boolean
  agent: boolean
  /** A program posted it: its emoji stands in place of the face. */
  isApp: boolean
  isPerson: boolean
  app: string
  forWho: string
  at: number
  saved: boolean
  remind: number
  /** Of another day the day is said, too. */
  remindStyle: 'time' | 'dateTime'
  hasRemind: boolean
  pinned: string
  hasPinned: boolean
  /** That it stands in the thread and in the conversation. */
  also: string
  hasAlso: boolean
  /** In kind 2: what they do, and not what happened. */
  me: boolean
  isEvent: boolean
  hasMenu: boolean
  /** Of kind 3: a day, or where new ones begin. */
  line: string
  hasLine: boolean
  lineTone: Tone
  passed: Passed
  card0: Card
  card1: Card
  card2: Card
  text: string
  /** The team's emoji in it. */
  images: MarkdownImages
  hasText: boolean
  /** "Show all 64 lines", where code in it is cut. */
  fold: string
  hasFold: boolean
  picture: HostFile | null
  aspect: number
  width: number
  hasPicture: boolean
  file0: Attached
  file1: Attached
  file2: Attached
  moreFiles: string
  hasMoreFiles: boolean
  reaction0: Reaction
  reaction1: Reaction
  reaction2: Reaction
  reaction3: Reaction
  reaction4: Reaction
  reaction5: Reaction
  hasReactions: boolean
  replies: string
  hasReplies: boolean
  /** The first two who answered, for their pictures. */
  replier0: string
  replier1: string
  hasReplier1: boolean
  fresh: string
  hasFresh: boolean
  note: string
  noteIcon: IconName
  noteTone: Tone
  hasNote: boolean
  failed: boolean
}

const PICTURES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif']
const LARGEST = 8 * 1024 * 1024
/** The most room a picture takes in the conversation, as in the app's own chat. A tap shows it whole. */
const WIDEST = 280
const TALLEST = 320

export const isPicture = (f: Message['files'][number]) => PICTURES.includes(f.mime) && f.size <= LARGEST

/** A file for the app to fetch by itself. It has no `key`: with one the app would keep what is private on the device. */
export const hostFile = (message: string, file: string): HostFile => ({
  fn: 'chat-client::file::part',
  payload: { message, file },
})

/** The picture of one of the team's emoji: a file of no message. */
export const emojiFile = (of: TeamEmoji): HostFile => ({ fn: 'chat-client::file::part', payload: { file: of.file.id } })

export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  const kb = bytes / 1024
  return kb < 1024 ? `${Math.round(kb)} KB` : `${(kb / 1024).toFixed(1)} MB`
}

export function fileIcon(f: { mime: string; name: string }): IconName {
  if (f.mime.startsWith('image/')) return 'image'
  if (f.mime.startsWith('video/')) return 'file-video'
  if (f.mime.startsWith('audio/')) return 'file-audio'
  if (/zip|tar|compressed/.test(f.mime)) return 'file-archive'
  if (/json|javascript|xml|x-sh/.test(f.mime)) return 'file-code'
  return f.mime.startsWith('text/') || f.mime === 'application/pdf' ? 'file-text' : 'file'
}

/**
 * A line break of the person is a line break: in Markdown it would be a space, and what follows a quote or a list would
 * be in it.
 * Code stays as it is.
 */
export function markdown(text: string): string {
  let code = false
  let before: 'quote' | 'item' | null = null
  return text
    .split('\n')
    .map((line) => {
      const isBlank = line.trim() === ''
      const isIn = before === 'item' && /^\s/.test(line)
      const is = QUOTE.test(line) ? 'quote' : ITEM.test(line) ? 'item' : null
      const out = !before || isBlank || isIn || is === before ? '' : '\n'
      const isFence = /^\s*```/.test(line)
      before = code || isFence || isBlank ? null : isIn ? before : is
      if (isFence) {
        code = !code
        return out + line
      }
      return code || isBlank ? line : `${out}${line}  `
    })
    .join('\n')
}
const QUOTE = /^ {0,3}>/
const ITEM = /^\s*([-*+]|\d{1,9}[.)])\s/

/** A block of code with more lines than this is cut, as in the ADE's page. */
const LONG = 20
const CUT = 16

/** The words with their long blocks of code cut, and how many lines the longest of these has: 0 when all is there. */
export function folded(text: string): [string, number] {
  const out: string[] = []
  let block: string[] | null = null
  let longest = 0
  const close = (code: string[]) => {
    if (code.length > LONG) {
      longest = Math.max(longest, code.length)
      out.push(...code.slice(0, CUT), '…')
    } else out.push(...code)
  }
  for (const line of text.split('\n')) {
    if (/^\s*```/.test(line)) {
      if (block) close(block)
      block = block ? null : []
      out.push(line)
    } else if (block) block.push(line)
    else out.push(line)
  }
  if (block) close(block)
  return [out.join('\n'), longest]
}

/** Pictures in one text at most, as the app draws them; more stay as their names. */
const MOST = 60
/** Code and addresses, which stay as they are, or `:ship_day:`. */
const CUSTOM = /(`+)[^\n]*?[^`\n]\1(?!`)|https?:\/\/[^\s<>]+|\]\([^)\s]*\)|(?<![\p{L}\p{N}]):([a-z0-9_-]{1,32}):/gu

/** Puts the pictures of the team's emoji for their names. */
export function withPictures(text: string, team: readonly TeamEmoji[]): { text: string; images: MarkdownImages } {
  const images: Record<string, MarkdownImages[string]> = {}
  if (team.length === 0 || !text.includes(':')) return { text, images }
  let code = false
  const lines = text.split('\n').map((line) => {
    if (/^\s*```/.test(line)) code = !code
    if (code) return line
    return line.replace(CUSTOM, (written, _tick, name) => {
      const own = name && team.find((e) => e.name === name)
      const address = `emoji:${name}`
      if (!own || (!images[address] && Object.keys(images).length >= MOST)) return written
      images[address] = {
        file: emojiFile(own),
        w: 32,
        h: 32,
        alt: written,
      }
      return `![${written}](${address})`
    })
  })
  return { text: lines.join('\n'), images }
}

function note(m: Message): [string, IconName, Tone] {
  if (m.error) return [`Not sent: ${m.error}`, 'circle-alert', 'danger']
  if (m.sending) return ['Waiting to be sent', 'clock', 'muted']
  if (m.doubt === 'changed_key')
    return ['Written with a key you have not accepted. Check it on their page.', 'triangle-alert', 'warning']
  if (m.doubt === 'removed_machine') return ['Written from a machine that was removed', 'triangle-alert', 'warning']
  return m.edited && !m.deleted ? ['Edited', 'pencil', 'faint'] : ['', 'pencil', 'faint']
}

const NO_FILE: Attached = { on: false, name: '', size: '', icon: 'file' }
const NO_REACTION: Reaction = { on: false, text: '', mine: false }
const NO_CARD: Card = { on: false, site: '', title: '', text: '', picture: null, hasPicture: false, mine: false }
const NOT_PASSED: Passed = { on: false, name: '', from: '', at: 0, text: '', images: {}, hasText: false }

/** Somebody else wrote it: only a page of the web is a link. Each has its place in the row. */
export const pagesOf = (m: Message) => (m.deleted ? [] : m.previews.filter((p) => /^https?:\/\//i.test(p.url)))

/** What the messages themselves do not say. */
export interface Around {
  /** The messages are those of a thread, where how many answered is plain to see. */
  inside: boolean
  /** The conversation in a sentence: `#launch`. */
  title: string
  me: string | undefined
  day(at: number): Day | undefined
  /** The emoji of somebody's status, or nothing. */
  status(name: string): string
  /** The person may write here. */
  writable: boolean
  /** The person asked for all of its code. */
  whole(message: string): boolean
  /** The team's own emoji. */
  team: readonly TeamEmoji[]
  people: readonly Person[]
  /** The message that somebody looked for: it is told from the others. */
  found: string | null
}

/** What was written, with the links and the people in it as one reads them. */
const written = (text: string, { people, me }: Around) => withNames(withLinks(text), people, me)

/** Where something was said that was passed on. A direct message is called by the other's name, who may have said it. */
export const fromOf = ({ title }: Pick<NonNullable<Message['forward']>, 'title'>) => {
  if (title === null) return 'from a private conversation'
  return title.startsWith('#') ? `from ${title}` : 'in a direct message'
}

const passed = (m: Message, words: string, around: Around): Passed => {
  const { forward: f } = m
  if (!f || m.deleted) return NOT_PASSED
  const { text, images } = f.deleted
    ? { text: '_The message was deleted_', images: {} }
    : withPictures(written(markdown(words), around), around.team)
  return {
    on: true,
    name: f.person.display_name,
    from: fromOf(f),
    at: f.at,
    text,
    images,
    hasText: text !== '',
  }
}

const name = (p: PersonRef, me: string | undefined) => (p.name === me ? 'you' : firstName(p.display_name))

function also(m: Message, { inside, title }: Around): string {
  if (!m.also || m.deleted) return ''
  if (inside) return `Also sent to ${title}`
  return `answered in a thread: ${named(m.about ?? '') || 'a message that was deleted'}`
}

/** What somebody did to a conversation: "Ana Souza added you". */
export function happened(m: Message, people: readonly Person[]): string {
  const { says, topic } = changeOf(m.happened ?? '', people)
  return `${m.mine ? 'You' : m.person.display_name} ${says}${topic}`
}

export function row(m: Message, before: Message | undefined, first: boolean, around: Around): Row {
  const { inside } = around
  const picture = m.deleted ? undefined : m.files.find(isPicture)
  const others = m.deleted ? [] : m.files.filter((f) => f !== picture)
  const file = (at: number): Attached => {
    const f = others[at]
    return f ? { on: true, name: f.name, size: size(f.size), icon: fileIcon(f) } : NO_FILE
  }
  const reaction = (at: number): Reaction => {
    const r = m.reactions[at]
    return r ? { on: true, text: `${r.emoji} ${r.people.length}`, mine: r.mine } : NO_REACTION
  }
  const pages = pagesOf(m)
  const card = (at: number): Card => {
    const p = pages[at]
    if (!p) return NO_CARD
    const { site, title, text, image } = p
    return {
      on: true,
      site,
      title: title || p.url,
      text,
      picture: image ? hostFile(m.id, image.id) : null,
      hasPicture: !!image,
      mine: m.mine && around.writable && m.seq > 0,
    }
  }
  const [told, noteIcon, noteTone] = note(m)
  const who = m.app?.name ?? m.person.display_name
  const does = m.me && !m.deleted
  const words = m.forward?.note ?? m.text
  const short = (text: string): [string, number] => (around.whole(m.id) || m.deleted ? [text, 0] : folded(text))
  const [cut, own] = short(words)
  const [cutThere, there] = short(m.forward?.text ?? '')
  const lines = Math.max(own, there)
  const said = does
    ? `_${literal(who)} ${written(m.text.replace(/\s+/g, ' ').trim(), around)}_`
    : written(markdown(cut), around)
  const { text, images } = m.deleted
    ? { text: '_This message was deleted_', images: {} }
    : withPictures(said, around.team)
  const aspect = picture?.width && picture.height ? Math.min(3, Math.max(0.5, picture.width / picture.height)) : 1.5
  const answered = !inside && m.replies?.count ? m.replies : null
  const pinned = m.pinned && !m.deleted ? `Pinned by ${name(m.pinned, around.me)}` : ''
  const beside = also(m, around)
  const status = m.app ? '' : around.status(m.person.name)
  return {
    key: m.id,
    kind: m.happened || does ? 2 : !first && follows(before, m) ? 1 : 0,
    name: m.happened ? happened(m, around.people) : who,
    status,
    hasStatus: status !== '',
    agent: m.agent && !m.app,
    isApp: !!m.app,
    isPerson: !m.app,
    app: m.app?.icon ?? '',
    forWho: m.app ? `for ${name(m.person, around.me)}` : '',
    at: m.at,
    saved: m.saved,
    remind: m.reminder ?? 0,
    remindStyle: isToday(m.reminder ?? 0) ? 'time' : 'dateTime',
    hasRemind: m.reminder !== null,
    pinned,
    hasPinned: pinned !== '',
    also: beside,
    hasAlso: beside !== '',
    me: does,
    isEvent: !!m.happened,
    hasMenu: !m.happened && !m.deleted,
    line: '',
    hasLine: false,
    lineTone: 'muted',
    passed: passed(m, cutThere, around),
    card0: card(0),
    card1: card(1),
    card2: card(2),
    text,
    images,
    hasText: text !== '',
    fold: lines ? `Show all ${lines} lines` : '',
    hasFold: lines > 0,
    picture: picture ? hostFile(m.id, picture.id) : null,
    aspect,
    width: Math.round(Math.min(WIDEST, TALLEST * aspect)),
    hasPicture: !!picture,
    file0: file(0),
    file1: file(1),
    file2: file(2),
    moreFiles: others.length > 3 ? `${others.length - 3} more ${others.length === 4 ? 'file' : 'files'}` : '',
    hasMoreFiles: others.length > 3,
    reaction0: reaction(0),
    reaction1: reaction(1),
    reaction2: reaction(2),
    reaction3: reaction(3),
    reaction4: reaction(4),
    reaction5: reaction(5),
    hasReactions: m.reactions.length > 0 && !m.deleted,
    replies: answered ? (answered.count === 1 ? '1 reply' : `${answered.count} replies`) : '',
    hasReplies: !!answered,
    replier0: answered?.people[0]?.display_name ?? '',
    replier1: answered?.people[1]?.display_name ?? '',
    hasReplier1: (answered?.people.length ?? 0) > 1,
    fresh: answered?.unread ? `${answered.unread} new` : '',
    hasFresh: !!answered?.unread,
    note: told,
    noteIcon,
    noteTone,
    hasNote: told !== '',
    failed: !!m.error,
  }
}

const NOBODY = {
  id: '',
  person: { name: '', display_name: '' },
  files: [],
  previews: [],
  reactions: [],
  text: '',
  at: 0,
}
const NOWHERE: Around = {
  inside: false,
  title: '',
  me: undefined,
  day: () => undefined,
  status: () => '',
  writable: false,
  whole: () => true,
  team: [],
  people: [],
  found: null,
}

/** A line across the messages. */
const line = (key: string, words: string, tone: Tone): Row => ({
  ...row({ ...NOBODY, reminder: null } as unknown as Message, undefined, true, NOWHERE),
  key,
  kind: 3,
  line: words,
  hasLine: words !== '',
  lineTone: tone,
})

export function rows(messages: readonly Message[], newAfter: number, around: Around): Row[] {
  const out: Row[] = []
  let marked = newAfter === 0
  let day: Day | undefined
  messages.forEach((m, i) => {
    let first = false
    const of = around.day(m.at)
    // One that waits here has the time it was written at, and stands last all the same.
    if (of && of.from !== day?.from && (!day || of.from > day.from)) {
      out.push(line(`day ${of.from}`, of.label, 'muted'))
      day = of
      first = true
    }
    if (!marked && m.seq > newAfter && !m.mine) {
      marked = true
      // At the top of what was loaded there is nothing read above it to tell it from.
      if (i > 0) out.push(line('new', 'New messages', 'accent'))
      first = true
    }
    if (m.id === around.found) {
      out.push(line('found', 'The message you opened', 'accent'))
      first = true
    }
    out.push(row(m, messages[i - 1], first, around))
  })
  return out
}

/** So many rows are the end of a list to the app, which says once for a number of rows that one of them is in view. */
const END = 5

/**
 * With an end that nobody sees, and that is in view only when the last message is. It is called by that message and by
 * what stands under the list now: a list at its end goes there again only when its last row is another one, and not
 * when it has less room.
 */
export const withEnd = (all: readonly Row[], under: string): readonly Row[] =>
  all.length > 0
    ? [
        ...all,
        ...Array.from({ length: END }, (_, i) => line(`end ${i} ${all[all.length - 1].key} ${under}`, '', 'muted')),
      ]
    : all
