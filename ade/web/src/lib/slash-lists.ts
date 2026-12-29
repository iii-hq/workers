import { useCallback, useMemo, useSyncExternalStore } from 'react'
import { onCatalog } from '@/lib/chat-capabilities'
import type { ChatSkills } from '@/lib/chat-skills'
import { isFunctionNotFound } from '@/lib/errors'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  COMPACT_COMMAND,
  fetchHarnessCommands,
  fetchSkillEntries,
  fuzzyFilterSlash,
  mergeSlashEntries,
  offSkillRows,
  parseOwnCommand,
  SKILL_PREFIX,
  SLASH_COMMANDS,
  type SlashCommand,
} from '@/lib/slash-commands'
import {
  type FoundWorkerCommand,
  fetchWorkerCommands,
  findWorkerCommand,
  leadingCommand,
  type TakenNames,
  type WorkerCommand,
  workerCommandsOf,
  workerCommandText,
} from '@/lib/worker-commands'

/**
 * What the `/` menu lists: iii's own commands, those of the chat's harness, of
 * the workers, and the skills. Those that are fetched are kept for every
 * composer of the page, so a menu opens with what is known and a failed read
 * costs nothing.
 */

/** A list this old is read again when a menu opens. */
const FRESH_MS = 30_000
/** An agent answers with nothing until it has started, so it is believed the
 *  second time only, this much later. */
const EMPTY_AGAIN_MS = 2_000
/** The longest a message waits for the lists that say whose command it is. */
const LOOK_MS = 3_000

interface SlashList<Entry = SlashCommand> {
  /** What the last read that worked brought. */
  entries: Entry[] | null
  /** The last read failed; `entries` are from before it. */
  failed: boolean
  loading: boolean
  /** The last read that worked brought nothing. */
  empty: boolean
  readAt: number
}

const NOTHING: SlashList<never> = {
  entries: null,
  failed: false,
  loading: false,
  empty: false,
  readAt: Number.NEGATIVE_INFINITY,
}
const SKILLS = 'skills'
const WORKERS = 'workers'
const NO_COMMANDS: readonly SlashCommand[] = []
/** An agent that has one of its own, as Claude Code does, need not list it. */
const GOAL = '/goal'
/** By source: `skills`, or a harness's id behind `harness:`. */
const lists = new Map<string, SlashList<SlashCommand | WorkerCommand>>()
const listeners = new Set<() => void>()
const reading = new Map<string, Promise<void>>()

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function put(
  source: string,
  patch: Partial<SlashList<SlashCommand | WorkerCommand>>,
) {
  lists.set(source, { ...(lists.get(source) ?? NOTHING), ...patch })
  for (const listener of listeners) listener()
}

/** Every worker command the page has seen, by its full name. One that is not in
 *  the list now has lost its worker: words typed after it were not for the agent. */
const known = new Map<string, WorkerCommand>()

const fullName = ({ worker, name }: WorkerCommand) =>
  `${worker}:${name}`.toLowerCase()

function remember(commands: WorkerCommand[]): WorkerCommand[] {
  for (const command of commands) known.set(fullName(command), command)
  return commands
}

async function readWorkers(): Promise<WorkerCommand[]> {
  return remember(await fetchWorkerCommands())
}

/** The commands that are gone, until somebody who typed one has heard of it. */
function departed(): WorkerCommand[] {
  const here = listOf<WorkerCommand>(WORKERS).entries ?? []
  const names = new Set(here.map(fullName))
  return [...known].flatMap(([name, one]) => (names.has(name) ? [] : [one]))
}

// A worker that starts or stops: the page reads the functions again anyway, and
// an open menu follows. The age of a list is for what no event tells.
onCatalog((response) => {
  const before = listOf<WorkerCommand>(WORKERS).entries
  const read = remember(workerCommandsOf(response))
  // Most events are about other functions: the menus keep what they have.
  const same = JSON.stringify(read) === JSON.stringify(before)
  put(WORKERS, {
    ...NOTHING,
    entries: same ? before : read,
    empty: read.length === 0,
    readAt: Date.now(),
  })
})

function ofAgent(source: string): boolean {
  return source.startsWith('harness:')
}

/** Reads a list that is missing or old. Resolves once it has been read. */
function refresh(
  source: string,
  read: () => Promise<(SlashCommand | WorkerCommand)[]>,
): Promise<void> {
  const running = reading.get(source)
  if (running) return running
  const list = lists.get(source) ?? NOTHING
  const fresh = ofAgent(source) && list.empty ? EMPTY_AGAIN_MS : FRESH_MS
  if (Date.now() - list.readAt < fresh) return Promise.resolve()
  const done = readList(source, list, read).finally(() =>
    reading.delete(source),
  )
  reading.set(source, done)
  return done
}

async function readList(
  source: string,
  list: SlashList<SlashCommand | WorkerCommand>,
  read: () => Promise<(SlashCommand | WorkerCommand)[]>,
) {
  put(source, { loading: true })
  // A newer one can come meanwhile, with the page's own read of the functions.
  const overtaken = () => listOf(source).readAt > list.readAt
  try {
    const entries = await read()
    if (overtaken()) return
    const empty = entries.length === 0
    const believed = !empty || !ofAgent(source) || list.empty
    put(source, {
      entries: believed ? entries : list.entries,
      empty,
      failed: false,
      loading: false,
      readAt: Date.now(),
    })
  } catch (error) {
    if (overtaken()) return
    // An engine that never had this list has nothing to say about it.
    const never = !list.entries && isFunctionNotFound(error)
    // What it answered before no longer counts: it may have started again.
    put(source, { ...NOTHING, entries: list.entries, failed: !never })
  }
}

/** `source` holds entries of this kind only: each is filled by one reader. */
function listOf<Entry = SlashCommand>(source: string): SlashList<Entry> {
  return (lists.get(source) as SlashList<Entry> | undefined) ?? NOTHING
}

function useList<Entry = SlashCommand>(source: string): SlashList<Entry> {
  return useSyncExternalStore(
    subscribe,
    () => listOf<Entry>(source),
    () => NOTHING,
  )
}

function agentOf(harness: string | undefined): string | null {
  return harness && harness !== DEFAULT_HARNESS_ID ? harness : null
}

/** `agent`: the commands of the chat's agent, null while they are unknown. */
function takenNames(
  page: readonly SlashCommand[],
  agent: readonly SlashCommand[] | null,
): TakenNames {
  if (!agent) return null
  // In small letters, as a typed command is looked up.
  const names = [...page, ...SLASH_COMMANDS, ...agent].map((e) =>
    e.command.toLowerCase(),
  )
  return new Set([...names, GOAL])
}

async function readAgent(agent: string): Promise<void> {
  const source = `harness:${agent}`
  const read = () => refresh(source, () => fetchHarnessCommands(agent))
  await read()
  const { empty, entries } = listOf(source)
  if (!empty || entries?.length === 0) return
  // A little longer: a timer can fire a moment early, and the list still count
  // as fresh.
  await new Promise((resolve) => setTimeout(resolve, EMPTY_AGAIN_MS + 50))
  await read()
}

function readCommands(agent: string | null): Promise<unknown> {
  return Promise.all([refresh(WORKERS, readWorkers), agent && readAgent(agent)])
}

/** Reads what a chat of `harness` has as commands, when that is missing or old:
 *  a draft can lead with one before any menu has opened. */
export function readCommandsOf(harness: string | undefined): void {
  void readCommands(agentOf(harness))
}

/** Waits for `reads`, but not for ever. */
async function inTime(reads: Promise<unknown>): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const tooLong = new Promise((resolve) => {
    timer = setTimeout(resolve, LOOK_MS)
  })
  await Promise.race([reads, tooLong])
  clearTimeout(timer)
}

function has(entries: readonly SlashCommand[], command: string): boolean {
  return entries.some((entry) => entry.command.toLowerCase() === command)
}

/** Nobody can say what it holds. One that is only slow to come again still has
 *  what it had. */
function unread({ entries, failed }: SlashList<unknown>): boolean {
  return failed || !entries
}

/** Whether the agent of a chat of `harness` has `command` itself. */
export async function agentHasCommand(
  harness: string | undefined,
  command: string,
): Promise<boolean | 'unread'> {
  const agent = agentOf(harness)
  if (!agent) return false
  const list = () => listOf(`harness:${agent}`)
  const known = () => has(list().entries ?? [], command)
  // An agent can bring its commands later than its first answer.
  if (!known()) await inTime(readAgent(agent))
  return known() || (unread(list()) ? 'unread' : false)
}

/**
 * The worker command `text` leads with in a chat of `harness`. Reads the lists
 * when they don't have it: no menu may have opened yet (a draft from before a
 * reload, a paste), or its worker started since. `unread`: they could not be
 * read, so nobody knows whether it is one.
 */
export async function findListedWorkerCommand(
  text: string,
  harness: string | undefined,
  page: readonly SlashCommand[],
): Promise<FoundWorkerCommand | 'unread' | null> {
  const word = leadingCommand(text)?.word
  if (!word || word.startsWith(SKILL_PREFIX)) return null
  // Nobody has to be asked whose these are.
  if (takenNames(page, [])?.has(word)) return null
  const agent = agentOf(harness)
  const taken = () =>
    takenNames(page, agent ? listOf(`harness:${agent}`).entries : [])
  const find = () =>
    findWorkerCommand(
      text,
      listOf<WorkerCommand>(WORKERS).entries ?? [],
      taken(),
    )
  if (!find() && taken()?.has(word)) return null
  // Also for one that is known: another worker can have the name by now. It
  // takes no time while the lists are fresh.
  await inTime(readCommands(agent))
  const found = find()
  const left = departed().filter((one) =>
    findWorkerCommand(text, [one], taken()),
  )
  // Whatever is said about them now, it is said once.
  for (const one of left) known.delete(fullName(one))
  if (left.length > 0 && found && 'command' in found) {
    // The words can be for the worker that had the name before.
    const { worker, name } = found.command
    return { choices: [`/${worker}:${name}`] }
  }
  if (found || taken()?.has(word)) return found
  // Its worker went away: it was meant as a command.
  if (left.length > 0 || unread(listOf(WORKERS))) return 'unread'
  // The agent's names are missing, and a worker has this one, or had it.
  const shared = [...known.values()].some(({ name }) => `/${name}` === word)
  return agent && shared && unread(listOf(`harness:${agent}`)) ? 'unread' : null
}

/**
 * Whether the words of a draft go to the agent of a chat of `harness`: not those
 * of a command that iii, the page or a worker carries out. Nor while the lists
 * that say whose a command is are not read: then nobody knows. `compact` and
 * `page` as in `useSlashEntries`, whose menu reads them.
 */
export function useGoesToAgent({
  harness,
  compact,
  page = NO_COMMANDS,
}: {
  harness: string | undefined
  compact: boolean
  page?: readonly SlashCommand[]
}): (text: string) => boolean {
  const other = agentOf(harness)
  const own = useList(`harness:${other ?? ''}`).entries
  const workers = useList<WorkerCommand>(WORKERS).entries
  return useCallback(
    (text) => {
      const word = leadingCommand(text)?.word
      if (!word || word === GOAL || word.startsWith(SKILL_PREFIX)) return true
      const isAgents = other !== null && has(own ?? [], word)
      const pages = parseOwnCommand(text, page)
      if (pages) return isAgents && pages.entry.yields === true
      if (isAgents) return true
      if (compact && word === COMPACT_COMMAND) return false
      if (!workers || (other && !own)) return false
      // All the page has seen: one whose worker has just left was meant as a
      // command too.
      const all = [...known.values()]
      return !findWorkerCommand(text, all, takenNames(page, other ? own : []))
    },
    [other, own, workers, compact, page],
  )
}

export interface SlashEntries {
  entries: SlashCommand[]
  /** The rows for what was typed behind the `/`, the best first. */
  find: (query: string) => SlashCommand[]
  /** What the menu still has to say about its lists. */
  note: string | null
  /** A menu opened: reads what is missing or old. */
  refresh: () => void
}

/**
 * The menu's entries in a chat of `harness`. `compact`: iii's `/compact` works
 * there. `page`: the commands the page around the composer carries out.
 * `leads`: the `/` starts the message; behind other words only skills and what
 * says so (`anywhere`) do anything. `chatSkills`: what is off in the chat.
 */
export function useSlashEntries({
  harness,
  compact,
  page = NO_COMMANDS,
  leads,
  chatSkills,
}: {
  harness: string | undefined
  compact: boolean
  page?: readonly SlashCommand[]
  leads: boolean
  chatSkills?: ChatSkills
}): SlashEntries {
  const other = agentOf(harness)
  const skills = useList(SKILLS)
  const usable = useMemo(
    () =>
      (skills.entries ?? []).filter(
        ({ skill }) => !(skill && chatSkills?.off(skill)),
      ),
    [skills.entries, chatSkills],
  )
  const own = useList(`harness:${other ?? ''}`)
  const workers = useList<WorkerCommand>(WORKERS)
  const entries = useMemo(() => {
    if (!leads) {
      return [...page.filter((entry) => entry.anywhere), ...usable]
    }
    const commands = (other ? (own.entries ?? []) : []).filter(
      // Codex writes its skills with a `$`; without one it can be a command of
      // its own that only has the skill's name.
      ({ command }) =>
        !chatSkills?.agentObeys ||
        !command.startsWith('/$') ||
        !chatSkills.off(command.slice(2)),
    )
    const taken = takenNames(page, other ? own.entries : [])
    const all = workers.entries ?? []
    const brought = all.map(
      (command): SlashCommand => ({
        command: workerCommandText(command, all, taken),
        id: command.functionId,
        description: command.description,
        origin: { kind: 'worker', label: command.worker },
        text: true,
      }),
    )
    // The agent has even the full name: sent, it would be the agent's.
    const free = brought.filter(
      ({ command }) => !taken?.has(command.toLowerCase()),
    )
    return mergeSlashEntries(
      [...commands, ...free, ...usable],
      [
        ...page.filter(
          (entry) => !entry.yields || !has(commands, entry.command),
        ),
        ...SLASH_COMMANDS.filter(
          (entry) => compact || entry.command !== COMPACT_COMMAND,
        ),
      ],
    )
  }, [
    other,
    own.entries,
    workers.entries,
    usable,
    chatSkills,
    compact,
    page,
    leads,
  ])
  const find = useCallback(
    (query: string) => {
      const found = fuzzyFilterSlash(query, entries)
      const off = chatSkills
        ? offSkillRows(query, skills.entries ?? [], chatSkills)
        : []
      // Named in full, it is what was meant, unless a command has that name.
      const name = `/${query.trim().toLowerCase()}`
      return has(found, name) ? [...found, ...off] : [...off, ...found]
    },
    [entries, skills.entries, chatSkills],
  )
  const refreshAll = useCallback(() => {
    void refresh(SKILLS, fetchSkillEntries)
    void readCommands(other)
  }, [other])
  const missing = [
    ...(skills.failed ? ['your skills'] : []),
    ...(other && own.failed && leads ? ["this agent's commands"] : []),
    ...(workers.failed && leads ? ["the workers' commands"] : []),
  ]
  const loading =
    (skills.loading && !skills.entries) ||
    (leads && workers.loading && !workers.entries) ||
    (Boolean(other) && leads && (own.loading || own.empty) && !own.entries)
  const note =
    missing.length > 0
      ? `Could not load ${missing.join(' and ')}. Open the menu again to retry.`
      : loading
        ? 'Loading more…'
        : null
  return { entries, find, note, refresh: refreshAll }
}
