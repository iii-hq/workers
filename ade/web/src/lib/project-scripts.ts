/**
 * A project's scripts (`harness::projects::*`, the record's `scripts`): the
 * list as the dialog edits it, and the folders a script runs with.
 *
 * The harness only keeps the list. A script's command is the person's own and
 * runs with the IDE worker's rights; it gets the project's folder and the
 * worktree's as environment variables, never as text inside the command.
 *
 * Only the record is ever run, never a file in a repository, and only after a
 * person has seen the command and said yes: by typing it into the dialog, or
 * when the script is about to run. This browser keeps that answer for the
 * command as it is; a changed one asks again, and so does another device.
 */
import {
  type ChatProject,
  NO_PROJECT,
  normalizeFolder,
  projectOf,
} from '@/lib/backend/projects'
import { getIiiClient } from '@/lib/iii-client'
import type { Conversation } from '@/types/chat'

/** The harness's limits (`project_worktrees.rs`). */
export const PROJECT_SCRIPTS_MAX = 50
export const SCRIPT_NAME_MAX = 60
export const SCRIPT_COMMAND_MAX = 4096

/**
 * The folder of the project's own checkout. Not `III_PROJECT_ROOT`: an iii
 * engine reads that one as its own project's folder and writes there.
 */
export const PROJECT_DIR_ENV = 'III_PROJECT_DIR'
/**
 * The checkout the script runs in: the worktree, or the main one for a chat
 * in no worktree. Always set, so that no path in a script starts at `/`.
 */
export const WORKTREE_DIR_ENV = 'III_WORKTREE_DIR'

export interface ProjectScript {
  id: string
  name: string
  command: string
  /** Runs in each worktree made for a new chat; one script at most. */
  on_worktree_create?: boolean
  /** With it: the new chat's first message goes out after the script. */
  wait?: boolean
  /** Runs in a chat's worktree when the person archives the chat in the console;
      one script at most. */
  on_done?: boolean
  /** What the dialog doesn't show (`icon`, later ones) is kept. */
  [field: string]: unknown
}

export function parseProjectScripts(raw: unknown): ProjectScript[] {
  if (!Array.isArray(raw)) return []
  return raw.filter(
    (script): script is ProjectScript =>
      script !== null &&
      typeof script === 'object' &&
      typeof script.id === 'string' &&
      typeof script.name === 'string' &&
      typeof script.command === 'string',
  )
}

/** What can't be seen, or turns the text around it: shown by its number. */
const UNSEEN =
  /(?![ \n\t])[\p{Cc}\p{Cf}\p{Co}\p{Cs}\p{Z}\p{Default_Ignorable_Code_Point}\u115f\u1160\u2800\u3164\uffa0]/gu

/** Also for a script's name, wherever a question has it. */
export function readableCommand(command: string): string {
  return command.replace(
    UNSEEN,
    (char) =>
      `⟨U+${(char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, '0')}⟩`,
  )
}

/** All of it is in sight in one line of the dialog, whatever the browser: no tab
    or wide character makes it longer than it counts. */
const inSight = (command: string) => /^[ -~]{1,60}$/.test(command)

type ScriptCommand = Pick<
  ProjectScript,
  'id' | 'command' | 'on_worktree_create' | 'on_done'
>

/** The project a script belongs to. */
export type ScriptProject = Pick<ChatProject, 'id' | 'folders'>

const timesOf = (script: ScriptCommand) => [
  script.on_worktree_create === true,
  script.on_done === true,
]

/** What a yes is about: the command, when it runs by itself, and the project's
    folders. One of them is what the command finds in `PROJECT_DIR_ENV`, so with
    others the same words run other files. */
const termsOf = (project: ScriptProject, script: ScriptCommand) => [
  script.command,
  ...timesOf(script),
  project.folders.map(normalizeFolder),
]

/** When a script also runs by itself, for the question before the yes: that is
    about these times as well. */
export function runsByItself(script: ScriptCommand): string | null {
  const times = [
    script.on_worktree_create ? 'in each new worktree' : null,
    script.on_done ? 'when you archive a chat in its worktree' : null,
  ].filter(Boolean)
  return times.length > 0
    ? `With your yes it also runs by itself ${times.join(', and ')}.`
    : null
}

/**
 * The commands somebody said yes to in this browser: one entry for each
 * script, with the exact command. Kept here and nowhere else.
 */
const ALLOWED_KEY = 'iii-allowed-scripts'
/** More than anybody has; the oldest go first. */
const ALLOWED_MAX = 500
/** What could not be stored, for as long as this page lives; empty for a yes
    that was taken back. It counts before what is stored. */
const allowedHere = new Map<string, string>()

const listeners = new Set<() => void>()

/** Hear of every yes that is given or taken back, also in another tab. */
export function onScriptAnswers(listener: () => void): () => void {
  listeners.add(listener)
  window.addEventListener('storage', listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', listener)
  }
}

const keyOf = (projectId: string, script: ScriptCommand) =>
  JSON.stringify([projectId, script.id])

function readAllowed(): Map<string, string> {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(ALLOWED_KEY) ?? '[]')
    const entries = (Array.isArray(kept) ? kept : []).filter(
      (entry): entry is [string, string] =>
        Array.isArray(entry) &&
        typeof entry[0] === 'string' &&
        typeof entry[1] === 'string',
    )
    return new Map(entries)
  } catch {
    return new Map()
  }
}

export function isAllowed(
  project: ScriptProject,
  script: ScriptCommand,
): boolean {
  const key = keyOf(project.id, script)
  const terms = JSON.stringify(termsOf(project, script))
  return (allowedHere.get(key) ?? readAllowed().get(key)) === terms
}

/** The person said yes to these commands, as they are. */
export function allowScripts(
  project: ScriptProject,
  scripts: readonly ScriptCommand[],
): void {
  keepAnswers(
    scripts.map((script) => [
      keyOf(project.id, script),
      JSON.stringify(termsOf(project, script)),
    ]),
  )
}

/** The person took these scripts away: put back by somebody, they ask again. */
export function forgetScripts(
  projectId: string,
  scripts: readonly ScriptCommand[],
): void {
  keepAnswers(scripts.map((script) => [keyOf(projectId, script), '']))
}

/** Store them: the terms of a yes, or nothing for one taken back. */
function keepAnswers(answers: readonly (readonly [string, string])[]): void {
  if (answers.length === 0) return
  // Read again: another tab may have added some.
  const kept = readAllowed()
  for (const [key, terms] of answers) {
    kept.delete(key)
    if (terms) kept.set(key, terms)
  }
  try {
    localStorage.setItem(
      ALLOWED_KEY,
      JSON.stringify([...kept].slice(-ALLOWED_MAX)),
    )
    for (const [key] of answers) allowedHere.delete(key)
  } catch {
    // This page knows it until it goes; the next one asks again.
    for (const [key, terms] of answers) allowedHere.set(key, terms)
  }
  for (const listener of listeners) listener()
}

/** For tests: a page that has just been opened. */
export function forgetAllowedHereForTests(): void {
  allowedHere.clear()
}

/**
 * What the person said yes to by setting it in the dialog: a command they
 * typed, and a time to run by itself they turned on. One that lost its time,
 * also to another script, only keeps a yes it had. A command that was there
 * before without a yes counts only when the field shows all of it: else it is
 * shown whole before it runs.
 */
export function typedScripts(
  project: ScriptProject,
  before: readonly ProjectScript[],
  sent: readonly ProjectScript[],
): ProjectScript[] {
  return sent.filter((script) => {
    const was = before.find(({ id }) => id === script.id)
    if (!was) return true
    if (!isAllowed(project, was) && !inSight(script.command)) return false
    if (was.command !== script.command) return true
    const times = timesOf(script)
    const timesBefore = timesOf(was)
    const changed = times.filter((time, at) => time !== timesBefore[at])
    return (
      changed.includes(true) || (changed.length > 0 && isAllowed(project, was))
    )
  })
}

export function newProjectScript(): ProjectScript {
  return {
    id: `script-${crypto.randomUUID().slice(0, 8)}`,
    name: '',
    command: '',
  }
}

/** The script that runs in each new worktree. */
export function setupScriptOf(
  scripts: readonly ProjectScript[],
): ProjectScript | null {
  return scripts.find((script) => script.on_worktree_create === true) ?? null
}

/** Run `id` in each new worktree, in place of the one that did, or no longer. */
export function withSetupScript(
  scripts: readonly ProjectScript[],
  id: string,
  on: boolean,
): ProjectScript[] {
  return scripts.map((script) => {
    if (script.id === id && on) return { ...script, on_worktree_create: true }
    if (script.id !== id && !script.on_worktree_create) return script
    const { on_worktree_create: _run, wait: _wait, ...rest } = script
    return rest as ProjectScript
  })
}

/** The script that runs when a chat is archived here. */
export function doneScriptOf(
  scripts: readonly ProjectScript[],
): ProjectScript | null {
  return scripts.find((script) => script.on_done === true) ?? null
}

/** Run `id` when a chat is archived, in place of the one that did, or no longer. */
export function withDoneScript(
  scripts: readonly ProjectScript[],
  id: string,
  on: boolean,
): ProjectScript[] {
  return scripts.map((script) => {
    if (script.id === id && on) return { ...script, on_done: true }
    if (!script.on_done) return script
    const { on_done: _run, ...rest } = script
    return rest as ProjectScript
  })
}

/**
 * The list as it is sent, without the rows nothing was typed in. A command stays
 * as it was typed: a shell can need the spaces at its ends.
 */
export function sentProjectScripts(
  scripts: readonly ProjectScript[],
): ProjectScript[] {
  return scripts
    .map((script) => ({
      ...script,
      name: script.name.trim(),
    }))
    .filter((script) => script.name || script.command.trim())
}

/** What the harness would refuse, said before it is asked. */
export function projectScriptsError(
  sent: readonly ProjectScript[],
): string | undefined {
  return sent.some((script) => !script.name || !script.command.trim())
    ? 'Each script needs a name and a command'
    : undefined
}

/** The project a chat belongs to: its own mark, else its folder's. */
export function projectOfChat<P extends Pick<ChatProject, 'id' | 'folders'>>(
  chat: Pick<Conversation, 'projectId' | 'workingDir'>,
  projects: readonly P[],
): P | null {
  if (chat.projectId === NO_PROJECT) return null
  if (chat.projectId)
    return projects.find((project) => project.id === chat.projectId) ?? null
  return projectOf(chat.workingDir, projects)
}

/** Where a script runs, and the folders it is told. */
export interface ScriptPlace {
  cwd: string
  env: Record<string, string>
}

interface Checkout {
  /** The checkout a folder is in: a worktree, or the main one. */
  top: string
  /** The repository's main checkout. */
  main: string
  /** The folder below `top`, with its slash; empty for `top` itself. */
  sub: string
  /** `top` is a worktree beside the main checkout. */
  linked: boolean
}

/** Git was asked and said nothing: that is no answer about the folder. */
class NoAnswer extends Error {}

/** The checkouts around `dir`; null in no git repository. Throws when git
    could not be asked. */
async function askCheckout(dir: string): Promise<Checkout | null> {
  const client = await getIiiClient()
  const read = await client.call<{
    exit_code: number | null
    stdout: string
    stderr?: string
  }>('shell::exec', {
    command: 'git',
    args: [
      'rev-parse',
      '--path-format=absolute',
      '--show-toplevel',
      '--git-common-dir',
      '--git-dir',
      '--show-prefix',
    ],
    cwd: dir,
    timeout_ms: 15_000,
  })
  if (read.exit_code !== 0) {
    if (read.exit_code === 128) return null
    const why = read.stderr?.trim() || 'git did not answer in time'
    throw read.exit_code === null ? new NoAnswer(why) : new Error(why)
  }
  const [top, common, gitDir, prefix = ''] = read.stdout.split('\n')
  if (!top || !common) return null
  const sub = prefix && `/${prefix.replace(/\/$/, '')}`
  // Git resolves links; the project's folders are as the person picked them.
  const picked = dir.endsWith(sub) ? dir.slice(0, dir.length - sub.length) : top
  // A bare repository has no main checkout: the one here stands for it.
  const main = common.endsWith('/.git') ? common.slice(0, -5) : top
  return {
    top: picked,
    main: main === top ? picked : main,
    sub,
    // A main checkout keeps the repository in its own git folder.
    linked: Boolean(gitDir) && gitDir !== common,
  }
}

/** `path` below `base`, with its slash; empty when it isn't below it. */
function below(base: string, path: string): string {
  return path.startsWith(`${base}/`) ? path.slice(base.length) : ''
}

/**
 * The project's folder in the main checkout, for a chat in `dir`: the
 * project's own folder there, or the whole checkout when the project has none
 * inside it (a folder that holds several repositories).
 */
function projectDir(
  dir: string,
  checkout: Checkout | null,
  project: Pick<ChatProject, 'folders'> | null,
): string {
  const own = (path: string) =>
    normalizeFolder(
      projectOf(
        path,
        (project?.folders ?? []).map((folder) => ({ folders: [folder] })),
      )?.folders[0] ?? '',
    )
  if (!checkout) return own(dir) || dir
  const { main, sub } = checkout
  const folder = own(main + sub)
  return below(main, folder) ? folder : main
}

/** A new worktree: the folder in it that stands for the project's. Throws when
    git could not be asked, as the script would run in another folder. */
export async function worktreeScriptPlace(
  /** The folder the chat was started in. */
  dir: string,
  worktree: string,
  project: Pick<ChatProject, 'folders'> | null,
): Promise<ScriptPlace> {
  const from = normalizeFolder(dir)
  const checkout = await askCheckout(from)
  const folder = projectDir(from, checkout, project)
  return {
    cwd: worktree + (checkout ? below(checkout.main, folder) : ''),
    env: { [PROJECT_DIR_ENV]: folder, [WORKTREE_DIR_ENV]: worktree },
  }
}

/** A chat's folder as it is, whether or not it is in a worktree. Throws as well
    when git doesn't answer: the script would be told another project's folder.
    Where there is no git there are no worktrees either. */
export async function chatScriptPlace(
  dir: string,
  project: Pick<ChatProject, 'folders'> | null,
): Promise<ScriptPlace> {
  const cwd = normalizeFolder(dir)
  const checkout = await askCheckout(cwd).catch((error) => {
    if (error instanceof NoAnswer) throw error
    return null
  })
  return {
    cwd,
    env: {
      [PROJECT_DIR_ENV]: projectDir(cwd, checkout, project),
      [WORKTREE_DIR_ENV]: checkout?.top ?? cwd,
    },
  }
}

const isIn = (path: string, folder: string) =>
  path === folder || path.startsWith(`${folder}/`)

/**
 * The same for a chat in a worktree made for it; null in a main checkout, in
 * no git repository, and in a worktree the person has as the project's own
 * folder. Throws when that can't be found out.
 */
export async function ownWorktreePlace(
  dir: string,
  project: Pick<ChatProject, 'folders'> | null,
): Promise<(ScriptPlace & { worktree: string }) | null> {
  const cwd = normalizeFolder(dir)
  const checkout = await askCheckout(cwd)
  if (!checkout?.linked) return null
  const own = (project?.folders ?? []).map(normalizeFolder)
  if (own.some((folder) => isIn(folder, checkout.top))) return null
  return {
    cwd,
    worktree: checkout.top,
    env: {
      [PROJECT_DIR_ENV]: projectDir(cwd, checkout, project),
      [WORKTREE_DIR_ENV]: checkout.top,
    },
  }
}
