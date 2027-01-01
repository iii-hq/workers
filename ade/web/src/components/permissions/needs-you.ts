/**
 * What waits on the person in one chat, as one list: the function calls the
 * approval gate holds and the cards an agent or its harness opened
 * (`harness::ask`). No React, no backend.
 */
import { callWords } from '@/components/function-call/call-words'
import {
  type AskEntry,
  type AskQuestion,
  type RequestMark,
  takesAnswer,
} from '@/lib/backend/ask-entries'
import { isAutoAcceptable } from '@/lib/backend/auto-accept-policy'
import { homePath } from '@/lib/conversation-import'
import type { FunctionCallMessage, Message } from '@/types/chat'

/** A function call the approval gate holds. */
export interface CallNeed {
  kind: 'call'
  /** One per hold: the same call held again is another request. */
  key: string
  messageId: string
  message: FunctionCallMessage & { sessionId: string; functionCallId: string }
  askedAt: number
}

/** A card of `harness::ask`: a question, or a worker's request. */
export interface AskNeed {
  kind: 'ask'
  key: string
  /** Its row in the transcript; a card can have none. */
  messageId?: string
  entry: AskEntry
  askedAt: number
}

export type Need = CallNeed | AskNeed

export function callNeedKey(message: FunctionCallMessage): string {
  return `call:${message.sessionId}/${message.functionCallId}/${message.pendingAt ?? ''}`
}

export function askNeedKey(
  entry: Pick<AskEntry, 'sessionId' | 'questionId'>,
): string {
  return `ask:${entry.sessionId}/${entry.questionId}`
}

/** Everything that waits, the oldest first. */
export function needsOf(
  messages: readonly Message[],
  entries: readonly AskEntry[],
  /** Question id → its row in the transcript. */
  rows: ReadonlyMap<string, string>,
): Need[] {
  const needs: Need[] = []
  for (const message of messages) {
    if (message.role !== 'function-call' || !message.pendingApproval) continue
    const { sessionId, functionCallId } = message
    if (!sessionId || !functionCallId) continue
    needs.push({
      kind: 'call',
      key: callNeedKey(message),
      messageId: message.id,
      message: { ...message, sessionId, functionCallId },
      askedAt: message.pendingAt ?? message.createdAt,
    })
  }
  for (const entry of entries) {
    if (!takesAnswer(entry)) continue
    const messageId = rows.get(entry.questionId)
    needs.push({
      kind: 'ask',
      key: askNeedKey(entry),
      ...(messageId ? { messageId } : {}),
      entry,
      askedAt: entry.askedAt ?? 0,
    })
  }
  return needs.sort((a, b) => a.askedAt - b.askedAt)
}

/** How a request is answered, which decides what the bar holds. */
type NeedShape =
  /** Deny, Always…, Allow once. */
  | 'permission'
  /** A folder outside the chat's own, for a call that already runs. */
  | 'folder'
  /** Decline, Deliver, Always deliver…. */
  | 'message'
  /** The agent's own questions, and any card without an object. */
  | 'questions'

export function needShape(need: Need): NeedShape {
  if (need.kind === 'call')
    return need.message.filesystemAccess ? 'folder' : 'permission'
  if (need.entry.permission) return 'permission'
  if (need.entry.heldMessage) return 'message'
  return 'questions'
}

export type NeedGlyph =
  | 'command'
  | 'edit'
  | 'read'
  | 'search'
  | 'web'
  | 'function'
  | 'agent'
  | 'folder'
  | 'message'
  | 'question'
  | 'terminal'

export interface NeedWords {
  glyph: NeedGlyph
  /** "Permission · Edit file". */
  kind: string
  /** What is asked, as an order the person gives: "Edit hooks.ts". */
  title: string
  /** What a denial names: "Deny npm test". */
  object: string
}

const upper = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

/** The last part of a path. */
export const lastPart = (path: string) =>
  path.split('/').filter(Boolean).at(-1) ?? path

/** Longest command shown in a title. A longer one is not cut, because what is
 *  left out could be the part that matters: the card shows it whole. */
const TITLE_COMMAND = 56

/** A command as part of a title, or `null` when it would not be whole. */
function titleCommand(command: string | undefined): string | null {
  const line = command?.trim()
  return line && !line.includes('\n') && line.length <= TITLE_COMMAND
    ? line
    : null
}

const plural = (n: number, one: string) => `${n} ${n === 1 ? one : `${one}s`}`

const CALL_KIND = {
  command: 'Command',
  sandbox: 'Command',
  edit: 'Edit file',
  create: 'Create file',
  delete: 'Delete file',
  move: 'Move file',
  read: 'Read file',
  folder: 'Read folder',
  search: 'Search files',
  web: 'Web',
  'web-search': 'Web search',
} as const

const FILE_VERB = {
  edit: 'Edit',
  create: 'Create',
  delete: 'Delete',
  move: 'Move',
  read: 'Read',
  folder: 'List',
} as const

function callNeedWords(message: FunctionCallMessage): NeedWords {
  const access = message.filesystemAccess
  if (access) {
    const folder = homePath(access.requestedRoot)
    return {
      glyph: 'folder',
      kind: 'Permission · Folder',
      title: `Use the folder ${folder}`,
      object: folder,
    }
  }
  const { functionId } = message
  const plain: NeedWords = {
    glyph: 'function',
    kind: 'Permission · Function',
    title: `Run ${functionId}`,
    object: functionId,
  }
  // A `content` list is how a result comes, and is read as one: a request that
  // has it would be named by something else than what it sends.
  if (Array.isArray((message.input as { content?: unknown } | null)?.content))
    return plain
  // The gate's own copy of the request, in the words of the calls it knows.
  const words = callWords(functionId, message.input, undefined, true)
  const { glyph, object, objectTitle } = words
  if (!words.title) return plain
  const kind =
    glyph in CALL_KIND
      ? `Permission · ${CALL_KIND[glyph as keyof typeof CALL_KIND]}`
      : plain.kind
  if (glyph === 'command' || glyph === 'sandbox') {
    const command = titleCommand(object)
    return {
      glyph: 'command',
      kind,
      title: `${command ? `Run ${command}` : 'Run a command'}${glyph === 'sandbox' ? ' in a sandbox' : ''}`,
      object: command ?? 'the command',
    }
  }
  if (glyph in FILE_VERB) {
    const verb = FILE_VERB[glyph as keyof typeof FILE_VERB]
    const paths = objectTitle?.split('\n') ?? []
    if (paths.length === 0) return { ...plain, kind }
    const what =
      paths.length === 1 ? (object ?? '') : plural(paths.length, 'file')
    return {
      glyph: glyph === 'read' || glyph === 'folder' ? 'read' : 'edit',
      kind,
      title: `${verb} ${what}`,
      object: what,
    }
  }
  if (glyph === 'web' && object) {
    const method = (message.input as { method?: unknown } | null)?.method
    const sends = typeof method === 'string' && method.toUpperCase() !== 'GET'
    const address = titleCommand(object) ?? object.split('/')[0]
    return {
      glyph: 'web',
      kind,
      title: sends
        ? `Send a ${method.toUpperCase()} request to ${address}`
        : `Fetch ${address}`,
      object: address,
    }
  }
  if ((glyph === 'search' || glyph === 'web-search') && object)
    return {
      glyph: 'search',
      kind,
      title:
        titleCommand(object) === null
          ? glyph === 'search'
            ? 'Search the files'
            : 'Search the web'
          : glyph === 'search'
            ? `Search for ${object}`
            : `Search the web for ${object}`,
      object: 'the search',
    }
  return plain
}

const PERMISSION_GLYPH: Readonly<Record<string, NeedGlyph>> = {
  shell: 'command',
  edit: 'edit',
  write: 'edit',
  read: 'read',
  search: 'search',
  fetch: 'web',
  agent: 'agent',
  function: 'function',
  mcp: 'function',
}

const detail = (details: Readonly<Record<string, unknown>>, key: string) =>
  typeof details[key] === 'string' && details[key]
    ? (details[key] as string)
    : undefined

/** The questions of a card in one line: "How many times should a hook try?". */
function questionTitle(questions: readonly AskQuestion[]): string {
  return splitQuestion(questions[0].question).lead
}

/** What the transcript and the bar call a request. */
export function needWords(need: Need): NeedWords {
  return need.kind === 'call'
    ? callNeedWords(need.message)
    : askWords(need.entry)
}

export function askWords(entry: AskEntry): NeedWords {
  const { permission, trust, terminal, heldMessage, questions } = entry
  if (permission) {
    const { details, kind } = permission
    const rel = detail(details, 'rel')
    return {
      glyph: PERMISSION_GLYPH[kind] ?? 'function',
      kind: `Permission · ${permission.kindLabel}`,
      title: upper(permission.plain),
      object:
        (kind === 'shell' ? titleCommand(detail(details, 'command')) : null) ??
        (rel ? lastPart(rel) : undefined) ??
        detail(details, 'host') ??
        detail(details, 'name') ??
        (kind === 'shell' ? 'the command' : 'this'),
    }
  }
  if (trust)
    return {
      glyph: 'folder',
      kind: 'Permission · Folder trust',
      title: `Trust ${trust.display}`,
      object: trust.display,
    }
  if (heldMessage)
    return {
      glyph: 'message',
      kind: 'Held message',
      title: `Message from ${heldMessage.sender}`,
      object: 'the message',
    }
  return {
    glyph: terminal ? 'terminal' : 'question',
    kind: terminal
      ? 'Terminal'
      : questions.length > 1
        ? `${questions.length} questions`
        : 'Question',
    title: questionTitle(questions),
    object: 'the question',
  }
}

/** What to look at before saying yes. The request's own marks for a harness's
 *  card; for a function, whether its name says that it changes things. */
export function needMarks(need: Need): readonly RequestMark[] {
  if (need.kind === 'ask')
    return need.entry.permission?.risk ?? need.entry.trust?.risk ?? []
  const { functionId, filesystemAccess } = need.message
  if (filesystemAccess || isAutoAcceptable(functionId)) return []
  return [
    {
      mark: 'destructive',
      tone: 'caution',
      text: 'Potentially destructive: it can change or delete data.',
    },
  ]
}

/** What "always" keeps, said before the person agrees to it. */
export interface AlwaysOption {
  /** What the decision is sent as. */
  value: string
  /** Where it holds: "This conversation". */
  where: string
  /** For how long, and where it is written. */
  note: string
  /** The button: exactly what it does. */
  action: string
  /** What runs without asking from then on. */
  rule: string
  plain: string
}

const SCOPE_WORDS: Readonly<Record<string, { where: string; note: string }>> = {
  session: {
    where: 'This conversation',
    note: 'Until this conversation ends. Never saved.',
  },
  project: {
    where: 'This project',
    note: 'Every conversation in this folder on this computer. Saved in .claude/settings.local.json.',
  },
  side_chat: { where: 'This side chat', note: 'Only this side chat.' },
}

/** What the sheet says before the rule: who stops asking, and about what. */
export function alwaysLead(need: Need, harness: string): string {
  if (need.kind === 'call')
    return need.message.filesystemAccess
      ? 'The agent reads and writes here without asking:'
      : 'The agent runs this without asking:'
  return need.entry.heldMessage
    ? 'These reach the agent without asking:'
    : `${harness} stops asking for this:`
}

/** The "always" answers a request takes, the narrowest first. None: it asks
 *  every time. `who`: the sub-agent whose chat made the call. */
export function alwaysOptions(
  need: Need,
  who: string | null = null,
): readonly AlwaysOption[] {
  if (need.kind === 'call') {
    const { functionId, namespace, filesystemAccess } = need.message
    if (filesystemAccess) {
      if (filesystemAccess.onceOnly) return []
      const rule = filesystemAccess.requestedRoot
      const plain = 'This folder and everything in it'
      return [
        {
          value: 'session',
          where: 'This session',
          note: 'Only this chat. You can revoke it in Filesystem access.',
          action: 'Allow this session',
          rule,
          plain,
        },
        {
          value: 'always',
          where: 'Every conversation',
          note: 'Joins the folders every conversation can use, now and in new ones.',
          action: 'Allow in every conversation',
          rule,
          plain,
        },
      ]
    }
    return [
      {
        value: 'always',
        where: who ? `Sub-agent · ${who}` : 'This conversation',
        note: who
          ? 'Only the sub-agent’s own chat, in every permission mode. You can remove it in Permissions.'
          : 'In every permission mode, not only now. You can remove it in Permissions.',
        action: who ? 'Always allow' : 'Always allow in this conversation',
        rule: functionId,
        plain: `Every later call, with any arguments${namespace ? `, in namespace ${namespace}` : ''}`,
      },
    ]
  }
  const { permission, heldMessage, questions } = need.entry
  const described = (label: string) =>
    questions[0].options.find((option) => option.label === label)
      ?.description ?? ''
  if (permission) {
    const order = ['side_chat', 'session', 'project']
    return permission.choices
      .filter((choice) => choice.kind === 'allow_always')
      .map((choice): AlwaysOption => {
        const scope = choice.scope ? SCOPE_WORDS[choice.scope] : undefined
        const plain = choice.rule?.plain ?? ''
        return {
          value: choice.label,
          where: scope?.where ?? choice.label,
          note: scope?.note ?? described(choice.label),
          action: choice.label,
          rule: choice.rule?.text || plain || permission.plain,
          plain: choice.rule?.text ? plain : '',
        }
      })
      .sort(
        (a, b) =>
          order.indexOf(scopeOf(permission.choices, a.value)) -
          order.indexOf(scopeOf(permission.choices, b.value)),
      )
  }
  if (heldMessage)
    return heldMessage.choices
      .filter((choice) => choice.kind === 'deliver_always')
      .map((choice) => ({
        value: choice.label,
        where: choice.label,
        note: described(choice.label),
        action: choice.label,
        rule: `Messages from ${heldMessage.sender}`,
        plain: described(choice.label),
      }))
  return []
}

function scopeOf(
  choices: readonly { label: string; scope?: string }[],
  label: string,
): string {
  return choices.find((choice) => choice.label === label)?.scope ?? 'project'
}

/**
 * How a denial with a reason reaches the agent. The gate takes the reason with
 * the denial. A card takes words as its answer only when its question has free
 * text, and reads words that are one of its own labels as that choice: "Allow
 * once" typed as a reason would allow. Both of those are denied first, and the
 * words follow as the person's next message.
 */
export function denialOf(
  need: Need,
  reason: string,
): { with: 'decision' } | { with: 'message' } {
  if (need.kind === 'call') return { with: 'decision' }
  const question = need.entry.questions[0]
  const bare = (text: string) =>
    text
      .trim()
      .replace(/[.!]+$/, '')
      .trim()
      .toLowerCase()
  const isLabel = question.options.some(
    (option) => bare(option.label) === bare(reason),
  )
  return question.freeText && !isLabel
    ? { with: 'decision' }
    : { with: 'message' }
}

/** Shortest text that splits at a sentence end when it holds no question mark. */
const SPLIT_SENTENCE_CHARS = 160

/**
 * A question and the context after it. Agents often lead with the question and
 * follow it with a paragraph, so the first `?` with more text after it ends the
 * question. The harness splits its own card the same way
 * (`harness/ui/src/lib/ask.ts`).
 */
export function splitQuestion(text: string): { lead: string; detail: string } {
  const trimmed = text.trim()
  const asked = /^([^?]*\?)\s+(\S[\s\S]*)$/.exec(trimmed)
  if (asked) return { lead: asked[1], detail: asked[2] }
  if (trimmed.length >= SPLIT_SENTENCE_CHARS) {
    const sentence = /^(.+?[.!])\s+([A-Z0-9§"'(][\s\S]*)$/.exec(trimmed)
    if (sentence) return { lead: sentence[1], detail: sentence[2] }
  }
  return { lead: trimmed, detail: '' }
}
