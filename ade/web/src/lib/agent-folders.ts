/**
 * The folders an agent worked in before a reply. A reply names files from where
 * the agent stood, and that isn't always the chat's folder: it ran `cd` into
 * another checkout, or a command with a folder of its own.
 */
import type { FunctionCallMessage, Message } from '@/types/chat'
import { entryIdOfMessage } from './sessions/entry-mapper'

export interface AgentFolders {
  folders: string[]
  /** False when a call could not be read: there may be another folder. */
  complete: boolean
}

/** More than these are not where the agent is any more. */
const FOLDERS = 4
/** How many calls whose arguments the page doesn't have are asked for. */
const CALLS = 100

/** A word with its quotes, what ends a command, or a comment. */
const TOKEN =
  /(?:[^\s;&|()"'\\#]|\\[\s\S]|"(?:[^"\\]|\\[\s\S])*"|'[^']*'|(?<=\S)#)+|[;&|()\n]|#[^\n]*/g
/** What may stand before a command, and changes nothing about where it runs. */
const BEFORE = /^(?:\w+=.*|[{!]|if|then|else|while|do|time|env|sudo|exec)$/
const SHELL = /^(?:ba|da|z|k)?sh$/

const unquoted = (word: string) =>
  word.replace(
    /"((?:[^"\\]|\\[\s\S])*)"|'([^']*)'|\\([\s\S])/g,
    (_, double, single, escaped) =>
      double?.replace(/\\(["\\$`])/g, '$1') ?? single ?? escaped,
  )

/** Where `path` leads from `from`. Null when only the shell knows: a variable,
    a pattern, a relative path from an unknown folder, or one that goes up,
    which a symlink may take elsewhere. */
function resolve(path: string, from: string | null): string | null {
  if (/[$`*?[\]{}\\\n~]|^-|^\/\//.test(path)) return null
  const absolute = path.startsWith('/')
  if (!absolute && (from === null || /(?:^|\/)\.\.(?:\/|$)/.test(path)))
    return null
  const names: string[] = []
  for (const name of (absolute ? path : `${from}/${path}`).split('/')) {
    if (name === '..') names.pop()
    else if (name !== '' && name !== '.') names.push(name)
  }
  return `/${names.join('/')}`
}

/** Runs one command in `at`: the folders it goes to, and where it leaves the
    shell. Whatever else a command does with its words, they are only words. */
function follow(
  argv: string[],
  at: string | null,
): { folders: (string | null)[]; at: string | null } {
  const start = argv.findIndex((word) => !BEFORE.test(word))
  const [program = '', ...words] = start < 0 ? [] : argv.slice(start)
  const name = program.slice(program.lastIndexOf('/') + 1)
  if (name === 'cd') {
    const to = words.find((word) => !/^-(?:[LPe@]+|-)$/.test(word))
    return { folders: [], at: to === undefined ? null : resolve(to, at) }
  }
  if (name === 'git') {
    let there = at
    for (let i = 0; words[i]?.startsWith('-'); i += 1) {
      if (words[i] === '-C') there = resolve(words[++i] ?? '', there)
      else if (words[i] === '-c') i += 1
    }
    return { folders: there === at ? [] : [there], at }
  }
  if (SHELL.test(name)) {
    const flag = words.findIndex((word) => /^-\w*c$/.test(word))
    const body = flag < 0 ? undefined : words[flag + 1]
    return { folders: body === undefined ? [] : foldersOfScript(body, at), at }
  }
  return { folders: [], at }
}

function foldersOfScript(script: string, from: string | null) {
  const folders: (string | null)[] = []
  let at = from
  let words: string[] = []
  const end = () => {
    const went = follow(words, at)
    folders.push(...went.folders)
    at = went.at
    words = []
  }
  for (const [token] of script.matchAll(TOKEN)) {
    // What follows is text for a program.
    if (/(?<!<)<<(?!<)/.test(token) && !/["']/.test(token[0])) break
    if (/^[;&|()\n]$/.test(token)) end()
    else if (!token.startsWith('#')) words.push(unquoted(token))
  }
  end()
  return [...folders, at]
}

const isText = (value: unknown) => typeof value === 'string'

/** The folders a call's arguments lead to: where its commands end up, and
    where Git ran. */
export function foldersOfCall(input: unknown, depth = 0): string[] {
  if (!input || typeof input !== 'object' || depth > 3) return []
  const { cwd, args, ...rest } = input as Record<string, unknown>
  // In a sandbox a path names another disk.
  const target = rest.target as { sandbox_id?: unknown } | null | undefined
  if (rest.sandbox_id || target?.sandbox_id) return []
  // The arguments of a recorded call may be wrapped in those of another.
  const inner = Object.values(input).flatMap((value) =>
    Array.isArray(value) ? [] : foldersOfCall(value, depth + 1),
  )
  const command = rest.command ?? rest.cmd
  const at = typeof cwd === 'string' ? resolve(cwd, null) : null
  let own: (string | null)[]
  if (Array.isArray(command) || Array.isArray(args)) {
    // No shell reads these: each is one word, whatever is in it.
    const went = follow([command, args].flat().filter(isText), at)
    own = [at, ...went.folders]
  } else {
    own = foldersOfScript(typeof command === 'string' ? command : '', at)
  }
  return [...inner, ...own].filter((folder) => folder !== null)
}

/**
 * The folders the calls before `messageId` worked in, the latest first. `load`
 * gets the arguments of the calls the page left out, by call id, from the
 * entries they are in. Not `complete` when it could not.
 */
export async function agentFolders(
  messages: readonly Message[],
  messageId: string | undefined,
  load: (entryIds: string[]) => Promise<ReadonlyMap<string, unknown>>,
): Promise<AgentFolders> {
  const reply = messages.findIndex((message) => message.id === messageId)
  const calls = messages
    .slice(0, Math.max(reply, 0))
    .filter(
      (message): message is FunctionCallMessage =>
        message.role === 'function-call',
    )
    .slice(-CALLS)
  const leftOut = calls.filter((call) => call.unloaded)
  const ids = new Set(leftOut.map((call) => entryIdOfMessage(call.id)))
  const loaded =
    ids.size > 0 ? await load([...ids]).catch(() => null) : undefined
  const folders = calls.flatMap((call) =>
    foldersOfCall(
      call.unloaded ? loaded?.get(call.functionCallId ?? '') : call.input,
    ),
  )
  return {
    folders: [...new Set(folders.reverse())].slice(0, FOLDERS),
    complete: loaded !== null,
  }
}
