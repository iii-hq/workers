/**
 * The composer's `/` command registry. Built-ins live in `SLASH_COMMANDS`;
 * the palette (`SlashCommandsPlugin`) merges in skills from iii-directory as
 * `/skill:<id>` and, in a conversation on another harness, that harness's own
 * commands (`useSlashEntries`). Both send paths in `ChatView` expand
 * every palette-known skill invocation in the text into an attachment block
 * via `expandSlashInvocations`.
 */

import {
  getSkill,
  listSkills,
  type SkillEntry,
  skillBodyWithBaseDir,
} from '@/lib/backend/directory-prompts'
import { getIiiClient } from '@/lib/iii-client'
import { SKILL_PREFIX, searchSlash } from '@/lib/slash-search'

/** Where a skill comes from, for its label in the menu. */
export interface SkillOrigin {
  kind: 'project' | 'personal' | 'worker' | 'kit'
  label: string
}

export interface SlashCommand {
  command: string
  /** What it is, when it can be written otherwise tomorrow (`/plan`, then
   *  `/kanban:plan`). */
  id?: string
  description: string
  origin?: SkillOrigin
  /** Picked as plain text, not a pill: words follow it, or an agent reads it. */
  text?: boolean
  /** Works behind other words too, as a skill does. */
  anywhere?: boolean
  /** Why it can't run in this chat now: listed, but not to be picked. */
  disabled?: string
  /** With words behind it, it is a sentence and no command. */
  alone?: boolean
  /** The chat's agent comes first when it has a command of this name. */
  yields?: boolean
  /** Picked, it acts at once and only its own letters go. */
  run?: () => void
}

/** A harness's own slash commands, `{ harness, commands: [{ name, description, input_hint? }] }`. */
export const HARNESS_COMMANDS_FN = 'harness::harnesses::commands'

/**
 * The `/` entries of a harness's own agent. An engine or harness without the
 * list answers none.
 */
export async function fetchHarnessCommands(
  harness: string,
): Promise<SlashCommand[]> {
  const client = await getIiiClient()
  const res = await client.call<{ commands?: unknown }>(HARNESS_COMMANDS_FN, {
    harness,
  })
  if (!Array.isArray(res?.commands)) return []
  // By name: an agent may report one twice, and the menu tells its rows apart
  // by it.
  const commands = new Map<string, SlashCommand>()
  for (const row of res.commands) {
    const { name, description } = (row ?? {}) as Record<string, unknown>
    if (typeof name !== 'string' || !name || commands.has(name)) continue
    commands.set(name, {
      command: `/${name}`,
      description: typeof description === 'string' ? description : '',
      text: true,
    })
  }
  return [...commands.values()]
}

export const COMPACT_COMMAND = '/compact'
export const CLEAR_COMMAND = '/clear'

/** Whether a queued message is the command: the harness takes it in any case. */
export function isClearCommand(text: string): boolean {
  return text.trim().toLowerCase() === CLEAR_COMMAND
}

export const SLASH_COMMANDS: SlashCommand[] = [
  {
    command: COMPACT_COMMAND,
    description:
      'summarise this session and free up context — add text to say what to keep or drop',
  },
]

/**
 * Recognise a `/compact` send. Anything after the command is one-shot guidance
 * for the summariser (what to keep, drop, or emphasise); the bare command
 * compacts with the default prompt. `null` when the text is not a compact
 * command — `/compaction`, or a `/compact` that does not lead the message, is
 * prose. A phone may write `/Compact`.
 */
export function parseCompactCommand(
  text: string,
): { instructions?: string } | null {
  const match = /^\/compact(?:\s([\s\S]*))?$/i.exec(text.trim())
  if (!match) return null
  const instructions = match[1]?.trim()
  return instructions ? { instructions } : {}
}

/** What a message that sets a goal says to reach, any other as it is. */
export function withoutGoalCommand(text: string): string {
  return text.replace(/^\s*\/goal\s+(?=\S)/i, '')
}

export interface OwnCommand {
  entry: SlashCommand
  /** What was written after it. */
  rest: string
}

/**
 * The command of `commands` a message leads with, in any capitals, and what
 * was written after it.
 */
export function parseOwnCommand(
  text: string,
  commands: readonly SlashCommand[],
): OwnCommand | null {
  const [, name, rest] = /^\s*(\/[\w-]+)(?:\s+([\s\S]*))?$/.exec(text) ?? []
  const entry = commands.find((c) => c.command === name?.toLowerCase())
  if (!entry || (entry.alone && rest?.trim())) return null
  return { entry, rest: rest ?? '' }
}

/**
 * Every entry matching `query`, best first (`slash-search.ts`), and the whole
 * list when it is empty: the menu scrolls.
 */
export function fuzzyFilterSlash(
  query: string,
  entries: SlashCommand[] = SLASH_COMMANDS,
): SlashCommand[] {
  return searchSlash(query, entries)
}

/** Built-ins first; dynamic entries shadowed by a built-in name are dropped. */
export function mergeSlashEntries(
  dynamic: SlashCommand[],
  builtins: SlashCommand[] = SLASH_COMMANDS,
): SlashCommand[] {
  const names = new Set(builtins.map((c) => c.command))
  return [...builtins, ...dynamic.filter((c) => !names.has(c.command))]
}

export type SlashInvocation = { kind: 'skill'; id: string }

export { SKILL_PREFIX }

/* A skill id is word segments joined by `.` or `/`, so it never ends in a
   separator: a sentence's trailing period stays outside the token. */
export const SKILL_ID_SOURCE = String.raw`[\w-]+(?:[./][\w-]+)*`

/* One `/skill:<id>` token wherever it sits after a start-of-text, whitespace
   or `(` — never inside a word or a path ("either/skill:x"). One capture
   group: the id. Compose it into other patterns; call `skillTokenRe()` to
   scan a string. */
export const SKILL_TOKEN_SOURCE = String.raw`(?<=^|[\s(])\/skill:(${SKILL_ID_SOURCE})`

export function skillTokenRe(): RegExp {
  return new RegExp(SKILL_TOKEN_SOURCE, 'g')
}

/** Every distinct `/skill:<id>` in the text, in order of first appearance. */
export function parseSlashInvocations(text: string): SlashInvocation[] {
  const seen = new Set<string>()
  const out: SlashInvocation[] = []
  for (const m of text.matchAll(skillTokenRe())) {
    const id = m[1]
    if (seen.has(id)) continue
    seen.add(id)
    out.push({ kind: 'skill', id })
  }
  return out
}

/**
 * What a `/` entry shows beside its glyph: the slug without the leading `/`
 * and without the `skill:` namespace — `/skill:coder/index` reads
 * `coder/index`, the way `@fn(engine::echo)` reads `engine::echo`.
 */
export function slashCommandLabel(command: string): string {
  if (command.startsWith(SKILL_PREFIX)) {
    return command.slice(SKILL_PREFIX.length)
  }
  return command.startsWith('/') ? command.slice(1) : command
}

/** Wrap a resolved body as the attachment block riding with the send. */
export function slashAttachmentBlock(
  inv: SlashInvocation,
  body: string,
): string {
  return `<skill id="${inv.id}">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\n${body}\n</skill>`
}

export function invocationCommand(inv: SlashInvocation): string {
  return `${SKILL_PREFIX}${inv.id}`
}

/**
 * Parse the header of a `<skill id="…">` block back into its invocation.
 * The exact inverse of `slashAttachmentBlock`.
 */
export function parseSlashBlockHeader(text: string): SlashInvocation | null {
  const skill = text.match(/^<skill id="([^"]+)">/)
  if (skill) return { kind: 'skill', id: skill[1] }
  return null
}

/**
 * The attachment chip a slash block collapses to — shared by the optimistic
 * send row and the transcript hydration path so both render identically.
 */
export function slashChip(
  inv: SlashInvocation,
  blockSize: number,
): { id: string; name: string; size: number; type: string } {
  const command = invocationCommand(inv)
  return {
    id: `slash-${command}`,
    name: command,
    size: blockSize,
    type: 'text/x-skill',
  }
}

/* The skills last fetched. The submit-time expander resolves ONLY these; a
 * `/skill:` no menu has fetched them for yet (a draft from before a reload, a
 * paste) fetches them once. */
let dynamicSlashEntries: SlashCommand[] | null = null

export function setDynamicSlashEntries(entries: SlashCommand[] | null): void {
  dynamicSlashEntries = entries
}

function skillOrigin(source: SkillEntry['source']): SkillOrigin | undefined {
  switch (source?.kind) {
    case 'local':
      return { kind: 'project', label: 'Project' }
    case 'global':
      return { kind: 'personal', label: 'Personal' }
    case 'worker':
      return { kind: 'worker', label: source.worker || 'Worker' }
    case 'kit':
      return { kind: 'kit', label: source.kit || 'Kit' }
    default:
      return undefined
  }
}

let skillReads = 0
let skillsFrom = 0

/** Every skill of iii-directory as a `/` entry; from then on a send knows them. */
export async function fetchSkillEntries(): Promise<SlashCommand[]> {
  const read = ++skillReads
  const skills = await listSkills(await getIiiClient())
  const entries = skills.map((skill) => ({
    command: `${SKILL_PREFIX}${skill.id}`,
    description: skill.description || skill.title,
    origin: skillOrigin(skill.source),
  }))
  // A menu and a send can read at once: the one that asked last knows best.
  if (read > skillsFrom) {
    skillsFrom = read
    setDynamicSlashEntries(entries)
  }
  // What the menu offers is what a send knows.
  return dynamicSlashEntries ?? entries
}

export type SlashExpansion =
  | { status: 'attached'; block: string; inv: SlashInvocation }
  | { status: 'failed'; command: string }

/**
 * Skill ids whose full body already rides in this conversation's context:
 * skill chips on messages after the last compaction marker. Compaction
 * summarises the earlier block away, so it stops counting as loaded.
 */
export function loadedSkillIds(
  messages: ReadonlyArray<{
    role: string
    kind?: string
    attachments?: ReadonlyArray<{ name: string; type: string }>
  }>,
): ReadonlySet<string> {
  const ids = new Set<string>()
  for (const m of messages) {
    if (m.role === 'system' && m.kind === 'compaction') {
      ids.clear()
      continue
    }
    for (const a of m.attachments ?? []) {
      if (a.type === 'text/x-skill' && a.name.startsWith(SKILL_PREFIX))
        ids.add(a.name.slice(SKILL_PREFIX.length))
    }
  }
  return ids
}

/**
 * Shared submit-time expansion for the fresh-send and queued-edit paths:
 * every palette-known `/skill:<id>` in the text — leading or mid-sentence,
 * each id once — resolves its body into an attachment block; `failed` means
 * the caller should warn and send the text as typed; so is every token when
 * the skills can't be read. One that names no skill is left alone, as is text
 * without any.
 *
 * A skill in `loaded` (see `loadedSkillIds`) expands to a short pointer
 * instead of refetching the body — the full block is already in context, so
 * a repeat invocation shouldn't cost another copy of it.
 */
export async function expandSlashInvocations(
  text: string,
  loaded?: ReadonlySet<string>,
): Promise<SlashExpansion[]> {
  const invocations = parseSlashInvocations(text)
  if (invocations.length === 0) return []
  const offered =
    dynamicSlashEntries ?? (await fetchSkillEntries().catch(() => null))
  if (!offered) {
    return invocations.map((inv) => ({
      status: 'failed',
      command: invocationCommand(inv),
    }))
  }
  return Promise.all(
    invocations
      .filter((inv) =>
        offered.some((e) => e.command === invocationCommand(inv)),
      )
      .map((inv) => expandOne(inv, loaded)),
  )
}

async function expandOne(
  inv: SlashInvocation,
  loaded?: ReadonlySet<string>,
): Promise<SlashExpansion> {
  const command = invocationCommand(inv)
  if (inv.kind === 'skill' && loaded?.has(inv.id)) {
    return {
      status: 'attached',
      block: `<skill id="${inv.id}">\nThis skill was already loaded by an earlier message in this conversation. Follow that skill block directly; do not reload it.\n</skill>`,
      inv,
    }
  }
  try {
    const client = await getIiiClient()
    const body = skillBodyWithBaseDir(await getSkill(client, inv.id))
    return { status: 'attached', block: slashAttachmentBlock(inv, body), inv }
  } catch {
    return { status: 'failed', command }
  }
}
