/**
 * The agents of the public ACP registry, as acp-client reads, installs and
 * removes them. The browser never asks the registry or a publisher itself.
 */
import { num, record, str, webLink } from '@/lib/backend/acp-sign-in'
import { getIiiClient } from '@/lib/iii-client'

/** One agent of the list. */
export interface RegistryAgent {
  id: string
  name: string
  version: string
  description: string
  /** Why it can't be installed here, for the person. Null: it may be. */
  refusal: string | null
  /** From npm: its page takes longer, npm looks inside the packages first. */
  npm: boolean
  /** The computer has it without iii, which runs it already. */
  present: boolean
}

export interface RegistryList {
  readAt: number
  /** Why the list is an older one. Null: it is not. */
  problem: string | null
  agents: RegistryAgent[]
  /** How many more fit than are listed. */
  more: number
}

/** What would come from npm, instead of one file. */
export interface FromNpm {
  package: string
  packages: number
  /** The SHA-256 of npm's list of all packages with their checksums. */
  list: string
}

/** What would be downloaded and started. */
export interface RegistryProgram {
  address: string
  /** Where the address leads in the end. */
  endsAt: string | null
  size: number | null
  sha256: string | null
  npm: FromNpm | null
  folder: string
  /** Empty for a library: a program of iii's own starts and loads it. */
  command: string[]
  env: [name: string, value: string][]
}

/** What a person sees before they say yes; `fingerprint` covers all of it. */
export interface RegistryPage {
  id: string
  name: string
  version: string
  description: string
  authors: string[]
  license: string | null
  website: URL | null
  repository: URL | null
  computer: string | null
  program: RegistryProgram | null
  refusal: string | null
  notes: string[]
  fingerprint: string
}

const STEPS = [
  'downloading',
  'checking',
  'unsigned',
  'starting',
  'done',
  'failed',
] as const
export type InstallStep = (typeof STEPS)[number]

export interface Install {
  id: string
  name: string
  version: string
  /** Of the page that was said yes to. */
  fingerprint: string
  step: InstallStep
  bytes: number
  size: number | null
  problem: string | null
  /** The person ended it: no failure to show. */
  stopped: boolean
  npm: boolean
  /** The worker started anew and knows nothing of it any more. */
  lost?: boolean
}

export interface InstalledVersion {
  name: string
  version: string
  fingerprint: string
  address: string
  /** Who signed it, on a Mac. */
  signed: string | null
  updatedFrom: string | null
  installedAt: number | null
}

export interface InstalledAgent {
  id: string
  /** acp-client's key for it; its harness is `acp-<agent>`. */
  agent: string
  /** The version that chats use. Null: nobody has looked at the first yet. */
  now: InstalledVersion | null
  before: InstalledVersion | null
  /** Installed, and no chat uses it before somebody looked at it. */
  next: InstalledVersion | null
  /** Another version the registry has. */
  listed: string | null
  /** Its next version comes from npm. */
  npm: boolean
  /** Its files were changed, so it doesn't start. False from an older worker. */
  changed: boolean
  /** Null when the worker predates the switch. */
  updateByItself: boolean | null
  updateNote: string | null
}

/**
 * npm looks inside every package first, one agent after the other: up to
 * three minutes each. `install` can have to ask it again.
 */
const PAGE_TIMEOUT_MS = 7 * 60_000
/** Both wait until the running install has ended. */
const END_TIMEOUT_MS = 60_000
/** Answered at once: a lost answer must not hold the page for minutes. */
const SHORT_TIMEOUT_MS = 10_000

type Fields = Record<string, unknown>

function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : []
}

function strings(value: unknown): string[] {
  return list(value).filter((item) => typeof item === 'string')
}

/** Null when one of them is something else: nothing is left out unsaid. */
function allStrings(value: unknown): string[] | null {
  const all = strings(value)
  return Array.isArray(value) && all.length === value.length ? all : null
}

const UNREADABLE =
  'The agent worker answered with something the ADE cannot read.'

function parseAgent(raw: unknown): RegistryAgent[] {
  const r = record(raw)
  const id = str(r.id)
  if (!id) return []
  return [
    {
      id,
      name: str(r.name) ?? id,
      version: str(r.version) ?? '',
      description: str(r.description) ?? '',
      refusal: str(r.refusal),
      npm: r.npm === true,
      present: r.present === true,
    },
  ]
}

function parseNpm(raw: unknown): FromNpm | null {
  const r = record(raw)
  const [name, packages, list] = [str(r.package), num(r.packages), str(r.list)]
  return name && packages && list ? { package: name, packages, list } : null
}

/** Null when a part a person has to see is missing or unreadable. */
function parseProgram(raw: unknown): RegistryProgram | null {
  const r = record(raw)
  const [address, folder] = [str(r.address), str(r.folder)]
  const command = allStrings(r.command)
  const env = Object.entries(record(r.env))
  const [sha256, npm] = [str(r.sha256), parseNpm(r.npm)]
  if (!address || !folder || !command) return null
  // Only npm brings libraries: any other program says how it starts.
  if (!command[0] && (command.length > 0 || !npm)) return null
  // One that says it is from npm has to say what comes.
  if (r.npm && !npm) return null
  if (!env.every(([, value]) => typeof value === 'string')) return null
  return {
    address,
    endsAt: str(r.ends_at),
    size: num(r.size),
    sha256,
    npm,
    folder,
    command,
    env: env as [string, string][],
  }
}

function parseRegistryPage(raw: unknown): RegistryPage {
  const r = record(raw)
  const [id, fingerprint] = [str(r.id), str(r.fingerprint)]
  if (!id || !fingerprint) throw new Error(UNREADABLE)
  const program = parseProgram(r.program)
  const notes = allStrings(r.notes)
  // Nobody can say yes to what the page can't show.
  const whole = notes?.length && program && (program.sha256 || program.npm)
  return {
    id,
    name: str(r.name) ?? id,
    version: str(r.version) ?? '',
    description: str(r.description) ?? '',
    authors: strings(r.authors),
    license: str(r.license),
    website: webLink(r.website),
    repository: webLink(r.repository),
    computer: str(r.computer),
    program,
    refusal: str(r.refusal) ?? (whole ? null : UNREADABLE),
    notes: notes ?? [],
    fingerprint,
  }
}

function parseInstall(raw: unknown): Install {
  const r = record(raw)
  const [id, fingerprint] = [str(r.id), str(r.fingerprint)]
  if (!id || !fingerprint) throw new Error(UNREADABLE)
  return {
    id,
    name: str(r.name) ?? id,
    version: str(r.version) ?? '',
    fingerprint,
    // A step of a newer worker: it goes on, and says how it ended.
    step: STEPS.find((step) => step === r.step) ?? 'checking',
    bytes: num(r.bytes) ?? 0,
    size: num(r.size),
    problem: str(r.problem),
    stopped: r.stopped === true,
    npm: r.npm === true,
  }
}

function parseVersion(raw: unknown): InstalledVersion | null {
  const r = record(raw)
  const [version, fingerprint] = [str(r.version), str(r.fingerprint)]
  if (!version || !fingerprint) return null
  return {
    name: str(r.name) ?? '',
    version,
    fingerprint,
    address: str(r.address) ?? '',
    signed: str(r.signed),
    updatedFrom: str(r.updated_from),
    installedAt: num(r.installed_at_ms),
  }
}

async function call(
  name: string,
  payload: Fields,
  timeoutMs?: number,
): Promise<unknown> {
  const client = await getIiiClient()
  return client.call(
    `acp-client::registry::${name}`,
    payload,
    timeoutMs ? { timeoutMs } : undefined,
  )
}

/** The words go no further than the engine. */
export async function searchRegistry(search: string): Promise<RegistryList> {
  // Without words the whole list, as it is short.
  const limit = search ? 50 : 200
  const r = record(await call('list', { search, limit }))
  return {
    readAt: num(r.read_at_ms) ?? 0,
    problem: str(r.problem),
    agents: list(r.agents).flatMap(parseAgent),
    more: num(r.more) ?? 0,
  }
}

/** Lets the worker know the registry's versions of today. */
export async function readRegistry(): Promise<void> {
  await call('list', { limit: 1 })
}

/** Asks the publisher or npm: only for an agent the person opened. */
export async function registryPage(id: string): Promise<RegistryPage> {
  return parseRegistryPage(await call('show', { id }, PAGE_TIMEOUT_MS))
}

export async function installAgent(
  id: string,
  fingerprint: string,
): Promise<Install> {
  return parseInstall(
    await call('install', { id, fingerprint }, PAGE_TIMEOUT_MS),
  )
}

/** Null when acp-client knows of no install of this agent: it started anew, or the install was dismissed or removed. */
export async function installStatus(id: string): Promise<Install | null> {
  const answer = await call('status', { id }, SHORT_TIMEOUT_MS)
  return record(answer).step === 'unknown' ? null : parseInstall(answer)
}

/** The answer for a program nobody signed. */
export async function answerUnsigned(
  id: string,
  fingerprint: string,
  start: boolean,
): Promise<Install> {
  return parseInstall(
    await call('answer', { id, fingerprint, start }, SHORT_TIMEOUT_MS),
  )
}

/** Ends it when it runs; one that failed is told no more. */
export async function stopInstall(
  id: string,
  fingerprint: string,
): Promise<Install> {
  return parseInstall(await call('stop', { id, fingerprint }, END_TIMEOUT_MS))
}

export async function installedAgents(): Promise<{
  agents: InstalledAgent[]
  /** Those that run, and those that failed. */
  installs: Install[]
}> {
  const r = record(await call('installed', {}, SHORT_TIMEOUT_MS))
  return {
    agents: list(r.agents).flatMap((raw) => {
      const agent = record(raw)
      const [id, key] = [str(agent.id), str(agent.agent)]
      if (!id || !key) return []
      return [
        {
          id,
          agent: key,
          now: parseVersion(agent.now),
          before: parseVersion(agent.before),
          next: parseVersion(agent.new),
          listed: str(agent.listed),
          changed: agent.changed === true,
          updateByItself:
            typeof agent.update_by_itself === 'boolean'
              ? agent.update_by_itself
              : null,
          updateNote: str(agent.update_note),
          npm: agent.npm === true,
        },
      ]
    }),
    installs: list(r.installs).map(parseInstall),
  }
}

/** The person looked at this version: chats use it from now on. */
export async function takeVersion(
  id: string,
  fingerprint: string,
): Promise<void> {
  await call('seen', { id, fingerprint })
}

export async function setAgentUpdates(
  id: string,
  fingerprint: string,
  enabled: boolean,
): Promise<void> {
  await call('updates', { id, fingerprint, enabled }, SHORT_TIMEOUT_MS)
}

export async function goBackTo(id: string, fingerprint: string): Promise<void> {
  await call('back', { id, fingerprint })
}

/** Answers what the person should know after it, if anything. */
export async function removeAgent(id: string): Promise<string | null> {
  const answer = await call('remove', { id }, END_TIMEOUT_MS)
  const note = (answer as { note?: unknown } | null)?.note
  return typeof note === 'string' && note ? note : null
}
