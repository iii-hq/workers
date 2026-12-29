/**
 * The folders an agent worked in before a reply. A reply names files from where
 * the agent stood, and that isn't always the chat's folder: it ran `cd` into
 * another checkout, or a command with a folder of its own.
 */
import type { FunctionCallMessage, Message } from '@/types/chat'
import { entryIdOfMessage } from './sessions/entry-mapper'

/** More than these are not where the agent is any more. */
const FOLDERS = 4
/** How many calls whose arguments the page doesn't have are asked for. */
const CALLS = 100

const OPERAND = String.raw`(?:"([^"]+)"|'([^']+)'|([^\s;&|()"'<>]+))`
/** `cd` and `git -C` where a command begins, also in `sh -c "cd /repo && …"`. */
const MOVES = new RegExp(
  String.raw`(?:^|[;&|(\n]|\b(?:ba|da|z)?sh\s+-\w*c\s+["']?)\s*(cd|git(?:\s+-c\s+\S+)*\s+-C)\s+(?:--\s+)?${OPERAND}`,
  'g',
)
/** What follows is on another machine, or in a container. */
const ELSEWHERE =
  /(?:^|[;&|(\n])\s*(?:sudo\s+)?(?:ssh|docker|podman|kubectl|chroot)\s/
const QUOTED = /"[^"]*"|'[^']*'/g
/** What a quote after this says is a folder, or a command of its own. */
const TAKES_QUOTE = /(?:\bcd|-C|\bcd\s+--|sh\s+-\w*c)\s+$/

/** The part of a command that runs here, without what it only quotes. */
function runsHere(script: string): string {
  const bare = script.replace(QUOTED, (quoted, at: number) =>
    TAKES_QUOTE.test(script.slice(0, at)) ? quoted : '""',
  )
  return bare.slice(0, ELSEWHERE.exec(bare)?.index)
}

/** Where `path` leads from `from`. Null when only the shell knows: a variable,
    a pattern, or a relative path from an unknown folder. */
function resolve(path: string, from: string | null): string | null {
  if (/[$`*?[\]{}\\\n~]|^-|^\/\//.test(path)) return null
  if (!path.startsWith('/') && from === null) return null
  const names: string[] = []
  const whole = path.startsWith('/') ? path : `${from}/${path}`
  for (const name of whole.split('/')) {
    if (name === '..') names.pop()
    else if (name !== '' && name !== '.') names.push(name)
  }
  return `/${names.join('/')}`
}

/** The folders a call's arguments lead to: where its commands end up, and
    where Git ran. */
export function foldersOfCall(input: unknown, depth = 0): string[] {
  if (!input || typeof input !== 'object' || depth > 3) return []
  const { cwd, command, cmd, args, ...rest } = input as Record<string, unknown>
  // In a sandbox a path names another disk.
  const target = rest.target as { sandbox_id?: unknown } | null | undefined
  if (rest.sandbox_id || target?.sandbox_id) return []
  // The arguments of a recorded call may be wrapped in those of another.
  const inner = Object.values(input).flatMap((value) =>
    Array.isArray(value) ? [] : foldersOfCall(value, depth + 1),
  )
  let at = typeof cwd === 'string' ? resolve(cwd, null) : null
  const words = [command ?? cmd, args].flat()
  const script = words.filter((word) => typeof word === 'string').join(' ')
  const git: (string | null)[] = []
  for (const match of runsHere(script).matchAll(MOVES)) {
    const [, move, double, single, bare] = match
    const to = resolve(double ?? single ?? bare, at)
    if (move === 'cd') at = to
    else git.push(to)
  }
  return [...inner, ...git, at].filter((folder) => folder !== null)
}

/**
 * The folders the calls before `messageId` worked in, the latest first. `load`
 * gets the arguments of the calls the page left out, by call id, from the
 * entries they are in.
 */
export async function agentFolders(
  messages: readonly Message[],
  messageId: string | undefined,
  load: (entryIds: string[]) => Promise<ReadonlyMap<string, unknown>>,
): Promise<string[]> {
  const reply = messages.findIndex((message) => message.id === messageId)
  const calls = messages
    .slice(0, Math.max(reply, 0))
    .filter(
      (message): message is FunctionCallMessage =>
        message.role === 'function-call',
    )
    .slice(-CALLS)
  const leftOut = calls.filter((call) => call.unloaded)
  const loaded =
    leftOut.length > 0
      ? await load([
          ...new Set(leftOut.map((call) => entryIdOfMessage(call.id))),
          // Those that are here still count.
        ]).catch(() => undefined)
      : undefined
  const folders = calls.flatMap((call) =>
    foldersOfCall(
      call.unloaded ? loaded?.get(call.functionCallId ?? '') : call.input,
    ),
  )
  return [...new Set(folders.reverse())].slice(0, FOLDERS)
}
