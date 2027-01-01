/**
 * The composer's `/` command registry. Built-ins live in `SLASH_COMMANDS`;
 * the palette (`SlashCommandsPlugin`) merges in skills from iii-directory as
 * `/skill:<id>`, or, in a conversation on another harness, that harness's own
 * commands (`fetchHarnessCommands`). Both send paths in `ChatView` expand
 * every palette-known skill invocation in the text into an attachment block
 * via `expandSlashInvocations`.
 */

import { getSkill, skillBodyWithBaseDir } from '@/lib/backend/directory-prompts'
import { getIiiClient } from '@/lib/iii-client'

export interface SlashCommand {
  command: string
  description: string
  /** Picked as plain text, not a pill: the harness's agent reads it. */
  text?: boolean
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
  return res.commands.flatMap((row: unknown) => {
    const { name, description } = (row ?? {}) as Record<string, unknown>
    if (typeof name !== 'string' || !name) return []
    return [
      {
        command: `/${name}`,
        description: typeof description === 'string' ? description : '',
        text: true,
      },
    ]
  })
}

export const COMPACT_COMMAND = '/compact'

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
 * prose.
 */
export function parseCompactCommand(
  text: string,
): { instructions?: string } | null {
  const match = /^\/compact(?:\s([\s\S]*))?$/.exec(text.trim())
  if (!match) return null
  const instructions = match[1]?.trim()
  return instructions ? { instructions } : {}
}

/**
 * Every entry matching `query`, the whole list when it is empty (the menu
 * scrolls; a person browsing their skills sees all of them). Name matches
 * rank before description-only matches, each group in list order.
 */
export function fuzzyFilterSlash(
  query: string,
  entries: SlashCommand[] = SLASH_COMMANDS,
  limit = Number.POSITIVE_INFINITY,
): SlashCommand[] {
  const q = query.trim().toLowerCase()
  if (!q) return entries.slice(0, limit)
  const byName: SlashCommand[] = []
  const byDescription: SlashCommand[] = []
  for (const c of entries) {
    if (c.command.toLowerCase().includes(q)) byName.push(c)
    else if (c.description.toLowerCase().includes(q)) byDescription.push(c)
  }
  return [...byName, ...byDescription].slice(0, limit)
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

export const SKILL_PREFIX = '/skill:'

/* A skill id is word segments joined by `.` or `/`, so it never ends in a
   separator: a sentence's trailing period stays outside the token. */
export const SKILL_ID_SOURCE = String.raw`[\w-]+(?:[./][\w-]+)*`

/* One `/skill:<id>` token wherever it sits after a start-of-text, whitespace
   or `(` — never inside a word or a path ("either/skill:x"). One capture
   group: the id. Compose it into other patterns; call `skillTokenRe()` to
   scan a string. */
export const SKILL_TOKEN_SOURCE = String.raw`(?<=^|[\s(])\/skill:(${SKILL_ID_SOURCE})`

/* With a word right in front of it a `/skill:<id>` isn't read as one, and a word
   right behind it is read as part of it. A composer that shows it as a chip
   writes a space between them. */
export const joinsSkillBefore = (text: string) =>
  /[\p{L}\p{M}\p{N}_.,;:!?。、！？-]$/u.test(text)
export const joinsSkillBehind = (text: string) => /^[./]?[\w-]/.test(text)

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

/* The entries the palette last fetched. The submit-time expander resolves
 * ONLY invocations the palette actually offered, so ordinary slash-prefixed
 * prose never fires a directory RPC. */
let dynamicSlashEntries: SlashCommand[] | null = null

export function setDynamicSlashEntries(entries: SlashCommand[] | null): void {
  dynamicSlashEntries = entries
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
 * the caller should warn and send the text as typed. Tokens the palette
 * never offered are left alone, as is text without any.
 *
 * A skill in `loaded` (see `loadedSkillIds`) expands to a short pointer
 * instead of refetching the body — the full block is already in context, so
 * a repeat invocation shouldn't cost another copy of it.
 *
 * `said`: skills the person asked for in words of their own (`skill-phrases`).
 * They go the same way.
 */
export async function expandSlashInvocations(
  text: string,
  loaded?: ReadonlySet<string>,
  said: readonly string[] = [],
): Promise<SlashExpansion[]> {
  const offered = dynamicSlashEntries ?? []
  const typed = parseSlashInvocations(text).filter((inv) =>
    offered.some((e) => e.command === invocationCommand(inv)),
  )
  const ids = new Set(typed.map((inv) => inv.id))
  const invocations = [
    ...typed,
    ...said
      .filter((id) => !ids.has(id))
      .map((id): SlashInvocation => ({ kind: 'skill', id })),
  ]
  return Promise.all(invocations.map((inv) => expandOne(inv, loaded)))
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
