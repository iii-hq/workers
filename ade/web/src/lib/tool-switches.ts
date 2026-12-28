/**
 * Skills and MCP servers, on or off (harness README, "Skills and MCP
 * servers, on or off"), pure: the switches as they come off the wire, the
 * table's rows and the words. The Chat settings' `tools` count in every
 * project, a project's `tools` before them; both hold only the names that
 * differ, and a name without a switch is on.
 */
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import type { McpServerEntry } from '@/lib/backend/mcp-servers'
import { DEFAULT_HARNESS_ID, type HarnessCatalog } from '@/lib/harnesses'

export type ToolKind = 'skills' | 'servers'
export const TOOL_KINDS: readonly ToolKind[] = ['skills', 'servers']

export type ToolSwitches = Record<ToolKind, Record<string, boolean>>
/** Only the names that change; `null` takes a name's switch away. */
export type ToolsPatch = Partial<
  Record<ToolKind, Record<string, boolean | null>>
>

/** One of a kind, as a control's label says it. */
export const KIND_WORDS: Record<ToolKind, string> = {
  skills: 'skill',
  servers: 'MCP server',
}

/** Names count without regard to case. */
export function toolKey(name: string): string {
  return name.trim().toLowerCase()
}

function parseNames(raw: unknown): Record<string, boolean> {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {}
  // Of two spellings of one name the harness takes the last in this order, and
  // it counts a value it can't read as off.
  const names = Object.entries(raw).sort(([a], [b]) => (a < b ? -1 : 1))
  const last = new Map(
    names.map(([name, on]) => [toolKey(name), [name, on === true] as const]),
  )
  return Object.fromEntries(last.values())
}

export function parseToolSwitches(raw: unknown): ToolSwitches {
  const record = (raw && typeof raw === 'object' ? raw : {}) as Record<
    string,
    unknown
  >
  return {
    skills: parseNames(record.skills),
    servers: parseNames(record.servers),
  }
}

/** The switch of `name` at one level; undefined when it has none. */
export function switchOf(
  switches: ToolSwitches,
  kind: ToolKind,
  name: string,
): boolean | undefined {
  const wanted = toolKey(name)
  return Object.entries(switches[kind]).find(
    ([kept]) => toolKey(kept) === wanted,
  )?.[1]
}

/** Where a switch is that turns a name off. */
export type OffLevel = 'project' | 'general'

/** Where `name` is off for a chat whose project has `project`: that switch
 *  counts first, then the general one. Null: it's on. */
export function offLevel(
  project: ToolSwitches | null,
  general: ToolSwitches,
  kind: ToolKind,
  name: string,
): OffLevel | null {
  const own = project ? switchOf(project, kind, name) : undefined
  if (own !== undefined) return own ? null : 'project'
  return switchOf(general, kind, name) === false ? 'general' : null
}

/** The name agents call a skill by: the directory's, else its id's last part. */
export function skillName(skill: Pick<SkillEntry, 'id' | 'name'>): string {
  return (
    skill.name?.trim() ||
    skill.id
      .replace(/\/index$/, '')
      .split('/')
      .pop() ||
    skill.id
  )
}

/* ── the table's rows ── */

export interface ToolRow {
  key: string
  kind: ToolKind
  name: string
  /** Its written title, when that says more than the name. */
  title?: string
  description: string
  /** Where a skill comes from (two when two share the name); a server's address. */
  places: string[]
  /** What the switch doesn't change. */
  note?: string
  /** A server turned off for all of iii: no switch here turns it on. */
  turnedOff?: true
  /** False when only its switch is left, null while its list isn't read. */
  installed: boolean | null
}

function placeOf({ source }: SkillEntry): string {
  switch (source?.kind) {
    case 'kit':
      return source.kit ? `the kit ${source.kit}` : 'a kit'
    case 'worker':
      return source.worker ? `the worker ${source.worker}` : 'a worker'
    case 'local':
      return 'the folder iii runs in'
    case 'global':
      return 'your home folder'
    case 'builtin':
      return 'iii itself'
    default:
      return ''
  }
}

/** The person's own first, then the kits', then the workers' many. */
function rank(skills: readonly SkillEntry[]): number {
  const order = { global: 0, local: 0, kit: 1, worker: 2, builtin: 2 }
  return Math.min(...skills.map((s) => (s.source ? order[s.source.kind] : 0)))
}

function skillRow(skills: SkillEntry[]): ToolRow {
  const [first] = skills
  const name = skillName(first)
  const words = skills.map(placeOf).filter(Boolean)
  // Copies in one place, or in places nobody names, are told apart by their ids.
  const places =
    new Set(words).size < skills.length && skills.length > 1
      ? skills.map((s) => (placeOf(s) ? `${placeOf(s)} (${s.id})` : s.id))
      : words
  return {
    key: `skills:${toolKey(name)}`,
    kind: 'skills',
    name,
    ...(first.title && toolKey(first.title) !== toolKey(name)
      ? { title: first.title }
      : {}),
    description: skills.find((s) => s.description)?.description ?? '',
    places,
    ...(skills.every((s) => s.disable_model_invocation)
      ? { note: 'Agents are never told of it. You can still pick it.' }
      : {}),
    installed: true,
  }
}

function serverRow(server: McpServerEntry): ToolRow {
  return {
    key: `servers:${toolKey(server.name)}`,
    kind: 'servers',
    name: server.name,
    description: server.title ?? '',
    places: server.target ? [server.target] : [],
    ...(server.disabled ? { turnedOff: true } : {}),
    installed: true,
  }
}

/**
 * One row per name of `kind`. A name in `switched` that isn't in the list
 * gets a row too, so its switch can be taken away. `listed` is null while
 * the list isn't read: the names in `kept` have a row then, switch or not.
 */
export function toolRows(
  kind: ToolKind,
  listed: readonly (SkillEntry | McpServerEntry)[] | null,
  switched: ToolSwitches,
  kept: readonly string[] = [],
): ToolRow[] {
  const rows: ToolRow[] = []
  if (kind === 'servers') {
    rows.push(...((listed ?? []) as McpServerEntry[]).map(serverRow))
    rows.sort((a, b) => a.name.localeCompare(b.name))
  } else {
    const byName = new Map<string, SkillEntry[]>()
    for (const skill of (listed ?? []) as SkillEntry[]) {
      const key = toolKey(skillName(skill))
      byName.set(key, [...(byName.get(key) ?? []), skill])
    }
    const groups = [...byName.values()].sort(
      (a, b) =>
        rank(a) - rank(b) || skillName(a[0]).localeCompare(skillName(b[0])),
    )
    rows.push(...groups.map(skillRow))
  }
  const known = new Set(rows.map((row) => row.key))
  const left: ToolRow[] = []
  for (const name of [
    ...Object.keys(switched[kind]),
    ...(listed ? [] : kept),
  ]) {
    const key = `${kind}:${toolKey(name)}`
    if (known.has(key)) continue
    known.add(key)
    const installed = listed ? false : null
    left.push({ key, kind, name, description: '', places: [], installed })
  }
  left.sort((a, b) => a.name.localeCompare(b.name))
  return [...left, ...rows]
}

/** The rows with a switch at this level before the others. */
export function switchedFirst(
  rows: ToolRow[],
  switched: ToolSwitches,
): ToolRow[] {
  const own = (row: ToolRow) =>
    switchOf(switched, row.kind, row.name) !== undefined
  return [...rows.filter(own), ...rows.filter((row) => !own(row))]
}

export function filterToolRows(rows: ToolRow[], query: string): ToolRow[] {
  const words = query.trim().toLowerCase().split(/\s+/)
  return rows.filter((row) => {
    const text = [row.name, row.title, row.description, ...row.places]
      .join(' ')
      .toLowerCase()
    return words.every((word) => text.includes(word))
  })
}

/** "From the kit iii/base and your home folder", cut after three. */
export function placesLine({ kind, places }: ToolRow): string {
  if (places.length === 0) return ''
  if (kind === 'servers') return places[0]
  const shown = places.slice(0, 3)
  const more = places.length - shown.length
  if (more > 0) shown.push(`${more} more`)
  const last = shown.pop()
  return `From ${shown.length ? `${shown.join(', ')} and ` : ''}${last}`
}

/* ── a project's choices ── */

/** `only`: on in this project, and off in general. */
export type ToolChoice = 'inherit' | 'on' | 'off' | 'only'

/** What was chosen and isn't saved yet, by row key. */
export type ToolDraft = Record<
  string,
  { kind: ToolKind; name: string; choice: ToolChoice }
>

export function choiceOf(
  row: Pick<ToolRow, 'key' | 'kind' | 'name'>,
  stored: ToolSwitches,
  draft: ToolDraft,
): ToolChoice {
  const chosen = draft[row.key]
  if (chosen) return chosen.choice
  const on = switchOf(stored, row.kind, row.name)
  return on === undefined ? 'inherit' : on ? 'on' : 'off'
}

/**
 * What a draft writes: in the project, and in general for `only`. Every chosen
 * name goes, also one that looks unchanged: another window may have switched it.
 */
export function draftPatches(draft: ToolDraft): {
  project?: ToolsPatch
  general?: ToolsPatch
} {
  const patches: { project?: ToolsPatch; general?: ToolsPatch } = {}
  const put = (
    level: 'project' | 'general',
    kind: ToolKind,
    name: string,
    on: boolean | null,
  ) => {
    const patch = patches[level] ?? {}
    patches[level] = { ...patch, [kind]: { ...patch[kind], [name]: on } }
  }
  for (const { kind, name, choice } of Object.values(draft)) {
    put('project', kind, name, choice === 'inherit' ? null : choice !== 'off')
    if (choice === 'only') put('general', kind, name, false)
  }
  return patches
}

/** `patch` without what it says of one name; undefined when nothing is left. */
export function withoutName(
  patch: ToolsPatch,
  kind: ToolKind,
  name: string,
): ToolsPatch | undefined {
  const { [kind]: names = {}, ...rest } = patch
  const others = Object.entries(names).filter(
    ([kept]) => toolKey(kept) !== toolKey(name),
  )
  const left: ToolsPatch = others.length
    ? { ...rest, [kind]: Object.fromEntries(others) }
    : rest
  return Object.keys(left).length > 0 ? left : undefined
}

/* ── the words ── */

export const TOOLS_TITLE = 'Skills and servers'
export const EVERYWHERE_LABEL = 'On in every project'

const NAMED = 3
/**
 * Which agents a switch reaches. iii's own always; of the others those that
 * say so. The ones that are not installed don't matter. Null: iii is alone.
 */
export function whoObeys({ harnesses }: HarnessCatalog): string | null {
  const others = harnesses.filter(
    ({ id, state }) =>
      id !== DEFAULT_HARNESS_ID && state !== 'install' && state !== 'soon',
  )
  if (others.length === 0) return null
  const not = others.filter(({ capabilities }) => !capabilities.tools_off)
  if (not.length === 0) return 'Every agent here goes by this.'
  const names = not.slice(0, NAMED).map(({ name }) => name)
  if (not.length > NAMED) names.push(`${not.length - NAMED} more`)
  const list = new Intl.ListFormat('en').format(names)
  return `${list} ${not.length === 1 ? "doesn't" : "don't"} go by this yet.`
}

/** "2 skills and 1 MCP server"; empty for none. */
function countText(skills: number, servers: number): string {
  return [
    skills ? `${skills} ${skills === 1 ? 'skill' : 'skills'}` : '',
    servers ? `${servers} MCP ${servers === 1 ? 'server' : 'servers'}` : '',
  ]
    .filter(Boolean)
    .join(' and ')
}

/** Settings › Chat's row: how many are off. */
export function toolsRowText(switches: ToolSwitches): string {
  const off = (kind: ToolKind) =>
    Object.values(switches[kind]).filter((on) => !on).length
  const count = countText(off('skills'), off('servers'))
  return count ? `Off: ${count}.` : 'Nothing is off in every project.'
}

/** The project's row: how many have a switch of its own, the draft's too. */
export function projectToolsText(
  stored: ToolSwitches,
  draft: ToolDraft,
): string {
  const own = (kind: ToolKind) => {
    const keys = new Set(
      Object.keys(stored[kind]).map((name) => `${kind}:${toolKey(name)}`),
    )
    for (const [key, chosen] of Object.entries(draft)) {
      if (chosen.kind !== kind) continue
      if (chosen.choice === 'inherit') keys.delete(key)
      else keys.add(key)
    }
    return keys.size
  }
  const [skills, servers] = [own('skills'), own('servers')]
  if (skills + servers === 0) return 'Same as everywhere.'
  const have = skills + servers === 1 ? 'has its' : 'have their'
  return `${countText(skills, servers)} ${have} own switch here.`
}

/** A choice's label; `general` is undefined while the settings aren't read. */
export function toolChoiceLabel(
  choice: ToolChoice,
  general: boolean | undefined,
): string {
  switch (choice) {
    case 'inherit':
      return general === undefined
        ? 'As everywhere'
        : `As everywhere (${general ? 'on' : 'off'})`
    case 'on':
      return 'On here'
    case 'off':
      return 'Off here'
    case 'only':
      return 'Only in this project'
  }
}

export const ONLY_HERE_HINT =
  'Saving switches it off in every other project and in chats without one. A project that says “On here” keeps it.'

/**
 * The project was saved, the general "off" of `patch` was not. `why` is null
 * when no answer came in time: then it may be off after all.
 */
export function stillOnText(patch: ToolsPatch, why: string | null): string {
  const names = Object.values(patch).flatMap((kind) => Object.keys(kind))
  const list = new Intl.ListFormat('en').format(names.map((n) => `“${n}”`))
  if (why === null) {
    return `The project is saved. It isn't certain that ${list} ${names.length === 1 ? 'is' : 'are'} off everywhere else.`
  }
  return `The project is saved. Still on everywhere: ${list}. ${why}`
}

/** What a `bad_setting` about `tools` says when the harness sent only the code. */
export const TOOLS_REJECTED = "These switches can't be saved"
