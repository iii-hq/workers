import type { HostFile, IconName, MarkdownImages, Tone } from '@iii-dev/native-ui'
import { follows } from '../../ui/src/order'
import type { Message, TeamEmoji } from './api'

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

/**
 * What a message shows, computed here: the app only draws it. A row of a List is drawn from one template, with no
 * loop in it, so what a message has several of (files, reactions, who answered) has a fixed number of places.
 */
export interface Row {
  key: string
  /** 0: a message with its author, 1: one more of the same person, 2: something that happened, 3: where new ones begin. */
  kind: 0 | 1 | 2 | 3
  name: string
  agent: boolean
  at: number
  text: string
  /** The team's emoji in it. */
  images: MarkdownImages
  hasText: boolean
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

/** A line break of the person is a line break: in Markdown it would be a space. Code stays as it is. */
export function markdown(text: string): string {
  let code = false
  return text
    .split('\n')
    .map((line) => {
      if (/^\s*```/.test(line)) {
        code = !code
        return line
      }
      return code || line.trim() === '' ? line : `${line}  `
    })
    .join('\n')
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

/** `inside`: in its own thread, where how many answered is plain to see. */
export function row(
  m: Message,
  before: Message | undefined,
  first: boolean,
  inside = false,
  team: readonly TeamEmoji[] = [],
): Row {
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
  const [words, noteIcon, noteTone] = note(m)
  const { text, images } = m.deleted
    ? { text: '_This message was deleted_', images: {} }
    : withPictures(markdown(m.text), team)
  const aspect = picture?.width && picture.height ? Math.min(3, Math.max(0.5, picture.width / picture.height)) : 1.5
  const answered = !inside && m.replies?.count ? m.replies : null
  return {
    key: m.id,
    kind: m.happened ? 2 : !first && follows(before, m) ? 1 : 0,
    name: m.happened ? `${m.mine ? 'You' : m.person.display_name} ${m.happened}` : m.person.display_name,
    agent: m.agent,
    at: m.at,
    text,
    images,
    hasText: text !== '',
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
    hasReactions: m.reactions.length > 0,
    replies: answered ? (answered.count === 1 ? '1 reply' : `${answered.count} replies`) : '',
    hasReplies: !!answered,
    replier0: answered?.people[0]?.display_name ?? '',
    replier1: answered?.people[1]?.display_name ?? '',
    hasReplier1: (answered?.people.length ?? 0) > 1,
    fresh: answered?.unread ? `${answered.unread} new` : '',
    hasFresh: !!answered?.unread,
    note: words,
    noteIcon,
    noteTone,
    hasNote: words !== '',
    failed: !!m.error,
  }
}

const NEW: Row = {
  ...row(
    {
      id: 'new',
      person: { name: '', display_name: '' },
      files: [],
      reactions: [],
      text: '',
      at: 0,
    } as unknown as Message,
    undefined,
    true,
  ),
  key: 'new',
  kind: 3,
}

export function rows(
  messages: readonly Message[],
  newAfter: number,
  inside = false,
  team: readonly TeamEmoji[] = [],
): Row[] {
  const out: Row[] = []
  let marked = newAfter === 0
  messages.forEach((m, i) => {
    let first = false
    if (!marked && m.seq > newAfter && !m.mine) {
      marked = true
      // At the top of what was loaded there is nothing read above it to tell it from.
      if (i > 0) out.push(NEW)
      first = true
    }
    out.push(row(m, messages[i - 1], first, inside, team))
  })
  return out
}
