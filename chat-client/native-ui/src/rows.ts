import { type HostFile, type Hue, type IconName, iii, type MarkdownImages, type Tone } from '@iii-dev/native-ui'
import { colourOfOption, figureOf, standing } from '../../ui/src/ask'
import { follows } from '../../ui/src/order'
import { changeOf } from '../../ui/src/telling'
import type { Day, Message, Person, PersonRef, TeamEmoji, Thing } from './api'
import { isToday } from './days'
import { draws13 } from './drawn'
import { crewOf, faceOf, figureOn, groundOf, pairOf } from './face'
import { literal, withLinks } from './links'
import { named, withNames } from './names'
import { dots, firstName, joined, QUESTION, tall } from './parts'

/** A reaction, drawn as a chip: `on` is false for the places a message has no reaction for. */
export interface Reaction {
  on: boolean
  text: string
  /** How many gave it, where the app draws that by itself. */
  count: string
  mine: boolean
  /** The chat's colour, on what the person said, too. */
  hue: 'teal' | 'none'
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
  /** Whose page it is, where the words of the message do not say it. */
  site: string
  hasSite: boolean
  title: string
  text: string
  picture: HostFile | null
  hasPicture: boolean
  /** Nearer to the edge beside a picture. */
  room: [number, number, number, number]
  /** The person can take it away. */
  mine: boolean
}

/** What was passed on, as it was said there. */
export interface Passed {
  on: boolean
  /** "Caio Lima, in #general" */
  by: string
  at: number
  /** A few words, in one line with who said them. */
  brief: string
  isBrief: boolean
  /** Any other, whole. */
  isLong: boolean
  text: string
  images: MarkdownImages
  hasText: boolean
}

/** One of the answers to a question. */
export interface Choice {
  on: boolean
  text: string
  /** Its colour, and a picture of nothing else for an older app. */
  fill: string
  ground: string | null
  /** The number of it, and a picture of that, large and in black, for an older app. */
  number: string
  figure: string | null
  hasFigure: boolean
  /** How large the number stands on it. */
  large: number
  /** It has no number: what it says stands large in its place. */
  isWords: boolean
  /** Those who chose it, as figures. */
  crew: string | null
  hasCrew: boolean
  /** Who chose it, under it, and how many of it they want together. */
  who: string
  mine: 'accent' | 'default'
  /** For who hears it. */
  label: string
}

export interface Asked {
  on: boolean
  question: string
  choice0: Choice
  choice1: Choice
  choice2: Choice
  choice3: Choice
  choice4: Choice
  /** How wide it is. */
  room: number
  /** How wide each answer is: where so many have no room side by side, some stand under the others. */
  wide: number
  /** How wide the numbers are drawn. */
  size: number
  /** Whom it waits for, or how it stands. */
  foot: string
}

/** Something of another worker, as it was when it was sent. */
export interface Shown {
  on: boolean
  icon: IconName
  hue: Hue
  /** "Kanban" */
  worker: string
  key: string
  title: string
  text: string
  hasText: boolean
  state: string
  stateTone: Tone
  /** With `lanes` they say it. */
  hasState: boolean
  /** The columns that a ticket goes through, and where it is. */
  lanes: { title: string; state: 'done' | 'active' | 'pending' }[]
  hasLanes: boolean
  /** The checks of a pull request: one part for each. */
  checks: number[]
  checkTones: Tone[]
  checkNames: string[]
  hasChecks: boolean
  /** The rows of a database, as bars. */
  bars: number[]
  barNames: string[]
  hasBars: boolean
  opens: boolean
}

export interface Spoken {
  on: boolean
  peaks: number[]
  length: string
  words: string
  hasWords: boolean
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
  /** The person's, as `Avatar` takes it. */
  face: string | null
  /** The emoji of their status, or the one of a program. */
  status: string
  hasStatus: boolean
  /** An agent or a program wrote it: it has two eyes in place of a face. */
  isBot: boolean
  isPerson: boolean
  /** "Pinned by Ana", "app, for Ana" */
  tag: string
  hasTag: boolean
  /** In a line of its own: beside the name there is no room for it. */
  hasLongTag: boolean
  at: number
  saved: boolean
  remind: number
  /** Of another day the day is said, too. */
  remindStyle: 'time' | 'dateTime'
  hasRemind: boolean
  /** That it stands in the thread and in the conversation. */
  also: string
  hasAlso: boolean
  /** In kind 2: what they do, and not what happened. */
  me: boolean
  isEvent: boolean
  hasMenu: boolean
  /** The team has it: there is something to react to, and to answer. */
  isSent: boolean
  /** Of kind 3: a day, or where new ones begin. */
  line: string
  hasLine: boolean
  lineTone: Tone
  passed: Passed
  card0: Card
  card1: Card
  card2: Card
  asked: Asked
  thing0: Shown
  thing1: Shown
  thing2: Shown
  thing3: Shown
  thing4: Shown
  voice: Spoken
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
  /** The first two who answered, as one picture, and how wide it is. */
  repliers: string | null
  repliersWidth: number
  lastReply: number
  lastStyle: 'time' | 'dateTime'
  fresh: string
  hasFresh: boolean
  note: string
  noteIcon: IconName
  /** That a message was edited is only said, as in the ADE: nothing is to be done about it. */
  hasNoteIcon: boolean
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
  return m.edited && !m.deleted ? ['(edited)', 'pencil', 'faint'] : ['', 'pencil', 'faint']
}

/** A place of a row with nothing in it. What it does not say is nothing to the app, too. */
const OFF: unknown = { on: false }

/** The workers that a card can be of, with what the page knows of any other. */
export const WORKERS: Record<string, { worker: string; icon: IconName; hue: Hue }> = {
  ticket: { worker: 'Kanban', icon: 'kanban', hue: 'purple' },
  pull: { worker: 'GitHub', icon: 'git-pull-request', hue: 'blue' },
  file: { worker: 'Storage', icon: 'hard-drive', hue: 'green' },
  rows: { worker: 'Database', icon: 'database', hue: 'rose' },
}
export const workerOf = (kind: string) =>
  WORKERS[kind] ?? { worker: kind.charAt(0).toUpperCase() + kind.slice(1), icon: 'box', hue: 'none' as const }

const TONES: Record<string, Tone> = { info: 'accent', success: 'success', warning: 'warning', danger: 'danger' }

/** Whether a press leads there. A page of the sender's own computer is on none of the phones. */
export const opens = (url: string) =>
  /^https?:/i.test(url) &&
  (!/^https?:\/\/(localhost|127\.)/i.test(url) || !['ios', 'android'].includes(iii.env.platform))

/** The checks in words: what failed is named, and the others are counted. */
const checked = (marks: Thing['marks']): string => {
  const bad = marks.filter((m) => m.tone === 'danger').map((m) => m.name)
  const good = marks.filter((m) => m.tone === 'success').length
  return dots(
    bad.length > 0 ? `Failed: ${bad.join(', ')}` : '',
    good > 0 ? `${good} of ${marks.length} checks passed` : bad.length > 0 ? '' : `${marks.length} checks`,
  )
}

export const shownOf = (t: Thing | undefined): Shown => {
  if (!t) return OFF as Shown
  const { kind, key, title, text, state, lanes, marks, rows } = t
  const at = lanes.indexOf(state)
  const tone = (of: string): Tone => TONES[of] ?? 'muted'
  const words = joined(
    '\n',
    text,
    marks.length > 0 && checked(marks),
    rows.map((r) => `${r.name} ${r.shown || r.value}`).join(' · '),
  )
  return {
    on: true,
    ...workerOf(kind),
    key,
    title,
    text: words,
    hasText: words !== '',
    state,
    stateTone: tone(t.tone),
    hasState: state !== '' && at < 0,
    lanes: lanes.map((lane, i) => ({ title: lane, state: i < at ? 'done' : i === at ? 'active' : 'pending' })),
    hasLanes: at >= 0,
    checks: marks.map(() => 1),
    checkTones: marks.map((m) => tone(m.tone)),
    checkNames: marks.map((m) => m.name),
    hasChecks: marks.length > 0,
    bars: rows.map((r) => r.value),
    barNames: rows.map((r) => r.name),
    hasBars: rows.length > 0,
    opens: opens(t.url),
  }
}

/** Minutes and seconds of a sound: `1:08`. */
export const clock = (seconds: number) =>
  `${Math.floor(seconds / 60)}:${String(Math.floor(seconds) % 60).padStart(2, '0')}`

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
  /** How large the faces are. */
  face: number
  /** So many letters have room beside a face, before the time. */
  letters: number
  /** How wide what stands under the name may be. */
  room: number
  /** The message that somebody looked for: it is told from the others. */
  found: string | null
}

/** What was written, with the links and the people in it as one reads them. */
const written = (text: string, { people, me }: Around) => withNames(withLinks(text), people, me)

/** Where something was said that was passed on. A direct message is called by the other's name, who may have said it. */
export const fromOf = ({ title }: Pick<NonNullable<Message['forward']>, 'title'>) => {
  if (title === null) return 'in a private conversation'
  return title.startsWith('#') ? `in ${title}` : 'in a direct message'
}

/** So many letters of what was passed on stand in one line with who said it. */
const BRIEF = 100

const passed = (m: Message, words: string, around: Around): Passed => {
  const { forward: f } = m
  if (!f || m.deleted) return OFF as Passed
  const { text, images } = f.deleted
    ? { text: '_The message was deleted_', images: {} }
    : withPictures(written(markdown(words), around), around.team)
  // What does not fit in the line is a press away, where the person may go there.
  const isBrief = f.can_open && !f.deleted && f.text.length <= BRIEF && !/[\n`]/.test(f.text.trim()) && text !== ''
  return {
    on: true,
    by: `${f.person.display_name}, ${fromOf(f)}`,
    at: f.at,
    brief: named(f.text),
    isBrief,
    isLong: !isBrief,
    text,
    images,
    hasText: text !== '',
  }
}

const name = (p: PersonRef, me: string | undefined) => (p.name === me ? 'you' : firstName(p.display_name))

/**
 * In an older app the button for more stands beside what follows another message of the same person, and takes so much
 * of its line.
 */
export const menuRoom = () => (draws13() ? 0 : 36)

/** How large a number stands on an answer so wide: all of it in one line. */
export const largeOn = (number: string, wide: number) =>
  Math.max(18, Math.min(48, Math.floor((wide - 20) / (number.length * 0.62 || 1))))

/** What a day of the week needs, and so much more on both sides. */
const LEAST = 72

const asked = ({ ask, deleted }: Message, { me }: Around, most: number): Asked => {
  if (!ask || deleted) return OFF as Asked
  const room = Math.min(QUESTION, most)
  const many = ask.options.length
  // Without its edge and the room beside that.
  const beside = (room - 24) / many < LEAST ? Math.ceil(many / 2) : many
  const wide = Math.floor((room - 18 - 6 * beside) / beside)
  const choice = (at: number): Choice => {
    const o = ask.options[at]
    if (!o) return OFF as Choice
    const number = figureOf(o.text)
    const colour = colourOfOption(o.text, at)
    const figure = number && !draws13() ? figureOn(number) : null
    const crew = crewOf(o.people.length)
    return {
      on: true,
      text: o.text,
      fill: colour,
      ground: draws13() ? null : groundOf(colour, wide - 8, tall()),
      number: number ?? '',
      figure,
      hasFigure: !!(draws13() ? number : figure),
      // Two lines of words under it leave it less room.
      large: Math.min(largeOn(number ?? '', wide), o.text.length * 7 > wide - 22 ? 36 : 48),
      isWords: !number,
      crew,
      hasCrew: !!crew,
      who: dots(
        o.total > 0 && `${o.total}`,
        o.people.map((p) => (p.name === me ? 'You' : firstName(p.display_name))).join(', ') ||
          (ask.answered > 0 ? 'Nobody' : ''),
      ),
      mine: o.mine ? 'accent' : 'default',
      label: o.mine ? `${o.text}, your answer` : o.text,
    }
  }
  return {
    on: true,
    question: named(ask.question),
    choice0: choice(0),
    choice1: choice(1),
    choice2: choice(2),
    choice3: choice(3),
    choice4: choice(4),
    room,
    wide,
    size: Math.min(48, wide - 18),
    foot: standing(ask, (p) => name(p, me)),
  }
}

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

/** What is drawn of the files: the first picture, and those that have a line. The sound of a voice message is neither. */
export function filesOf(m: Message) {
  const all = m.deleted ? [] : m.files.filter((f) => f.id !== m.voice?.file.id)
  const picture = all.find(isPicture)
  return { picture, others: all.filter((f) => f !== picture) }
}

export function row(m: Message, before: Message | undefined, first: boolean, around: Around): Row {
  const { inside } = around
  const { picture, others } = filesOf(m)
  const file = (at: number): Attached => {
    const f = others[at]
    return f ? { on: true, name: f.name, size: size(f.size), icon: fileIcon(f) } : (OFF as Attached)
  }
  const reaction = (at: number): Reaction => {
    const r = m.reactions[at]
    return r
      ? {
          on: true,
          text: draws13() ? r.emoji : `${r.emoji} ${r.people.length}`,
          count: draws13() ? `${r.people.length}` : '',
          mine: r.mine,
          hue: r.mine ? 'teal' : 'none',
        }
      : (OFF as Reaction)
  }
  const pages = pagesOf(m)
  const card = (at: number): Card => {
    const p = pages[at]
    if (!p) return OFF as Card
    const { site, title, text, image } = p
    return {
      on: true,
      site,
      hasSite: !m.said.includes(site),
      title: title || p.url,
      text,
      picture: image ? hostFile(m.id, image.id) : null,
      hasPicture: !!image,
      room: draws13() ? (image ? [0, 14, 0, 0] : [13, 14, 13, 14]) : image ? [6, 14, 6, 6] : [12, 14, 12, 14],
      mine: m.mine && around.writable && m.seq > 0,
    }
  }
  const [told, noteIcon, noteTone] = note(m)
  const who = m.app?.name ?? m.person.display_name
  const does = m.me && !m.deleted
  const words = m.forward?.note ?? m.said
  const spoken = m.deleted ? null : m.voice
  const thing = (at: number) => shownOf(m.deleted ? undefined : m.things[at])
  const short = (text: string): [string, number] => (around.whole(m.id) || m.deleted ? [text, 0] : folded(text))
  const [cut, own] = short(words)
  const [cutThere, there] = short(m.forward?.text ?? '')
  const lines = Math.max(own, there)
  const said = does
    ? `_${literal(who)} ${written(words.replace(/\s+/g, ' ').trim(), around)}_`
    : written(markdown(cut), around)
  const { text, images } = m.deleted
    ? { text: '_This message was deleted_', images: {} }
    : withPictures(said, around.team)
  const aspect = picture?.width && picture.height ? Math.min(3, Math.max(0.5, picture.width / picture.height)) : 1.5
  const answered = !inside && m.replies?.count ? m.replies : null
  const pinned = m.pinned && !m.deleted ? `Pinned by ${name(m.pinned, around.me)}` : ''
  const beside = also(m, around)
  // A robot says no more than the two eyes do.
  const status = m.app ? m.app.icon.replace('🤖', '') : around.status(m.person.name)
  const tag = dots(m.app ? `app, for ${name(m.person, around.me)}` : m.agent ? 'agent' : '', pinned)
  const isLong = !does && who.length + tag.length > around.letters
  const [first0, first1] = answered?.people ?? []
  const kind = m.happened || does ? 2 : !first && follows(before, m) ? 1 : 0
  return {
    key: m.id,
    kind,
    name: m.happened ? happened(m, around.people) : who,
    status,
    hasStatus: status !== '',
    face: m.agent || m.app || m.happened || !m.person.name ? null : faceOf(m.person, around.face),
    isBot: m.agent || !!m.app,
    isPerson: !m.agent && !m.app,
    tag,
    hasTag: tag !== '' && !isLong,
    hasLongTag: tag !== '' && isLong,
    at: m.at,
    saved: m.saved,
    remind: m.reminder ?? 0,
    remindStyle: isToday(m.reminder ?? 0) ? 'time' : 'dateTime',
    hasRemind: m.reminder !== null,
    also: beside,
    hasAlso: beside !== '',
    me: does,
    isEvent: !!m.happened,
    hasMenu: !m.happened && !m.deleted,
    isSent: m.seq > 0,
    line: '',
    hasLine: false,
    lineTone: 'muted',
    passed: passed(m, cutThere, around),
    card0: card(0),
    card1: card(1),
    card2: card(2),
    asked: asked(m, around, around.room - (kind === 1 ? menuRoom() : 0)),
    thing0: thing(0),
    thing1: thing(1),
    thing2: thing(2),
    thing3: thing(3),
    thing4: thing(4),
    voice: spoken
      ? {
          on: true,
          peaks: spoken.peaks.map((peak) => peak / 100),
          length: clock(spoken.seconds),
          words: spoken.words,
          hasWords: spoken.words !== '',
        }
      : (OFF as Spoken),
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
    repliers: first1 ? pairOf(first0.name, first1.name) : first0 ? pairOf(first0.name) : null,
    repliersWidth: first1 ? 28 : 20,
    lastReply: answered?.last_at ?? 0,
    lastStyle: isToday(answered?.last_at ?? 0) ? 'time' : 'dateTime',
    fresh: answered?.unread ? `${answered.unread} new` : '',
    hasFresh: !!answered?.unread,
    note: told,
    noteIcon,
    hasNoteIcon: noteTone !== 'faint',
    noteTone,
    hasNote: told !== '',
    failed: !!m.error,
  }
}

/** A line across the messages. Of the rest of a row it has nothing. */
const line = (key: string, words: string, lineTone: Tone) =>
  ({ key, kind: 3, line: words, hasLine: words !== '', lineTone }) as Row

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
      if (i > 0) out.push(line('new', 'New messages', 'muted'))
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
