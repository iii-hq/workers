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
/** `cd /repo`, also as `sh -c "cd /repo && …"`, and `git -C /repo status`. */
const CHANGES = new RegExp(
  String.raw`(?:^|[\s;&|("'])(?:cd|git(?:\s+-c\s+\S+)*\s+-C)\s+(?:--\s+)?${OPERAND}`,
  'g',
)

/** An absolute path as it is written: only the shell knows what a variable or
    a pattern in it stands for. */
function literal(path: string | undefined): path is string {
  return path !== undefined && /^\/(?!\/)[^$`*?[\]{}\\\n]*$/.test(path)
}

/** The folders a call's arguments name, in the order they are used. */
export function foldersOfCall(input: unknown, depth = 0): string[] {
  if (!input || typeof input !== 'object' || depth > 3) return []
  const { cwd, command, cmd, args } = input as Record<string, unknown>
  const words = [command ?? cmd, args].flat()
  const script = words.filter((word) => typeof word === 'string').join(' ')
  const changed = [...script.matchAll(CHANGES)].map(
    ([, double, single, bare]) => double ?? single ?? bare,
  )
  return [
    // The arguments of a recorded call may be wrapped in those of another.
    ...Object.values(input).flatMap((value) =>
      Array.isArray(value) ? [] : foldersOfCall(value, depth + 1),
    ),
    ...[typeof cwd === 'string' ? cwd : undefined, ...changed].filter(literal),
  ]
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
        ])
      : undefined
  const folders = calls.flatMap((call) =>
    foldersOfCall(
      call.unloaded ? loaded?.get(call.functionCallId ?? '') : call.input,
    ),
  )
  const latest = folders
    .reverse()
    .map((folder) => folder.replace(/(?<=.)\/+$/, ''))
  return [...new Set(latest)].slice(0, FOLDERS)
}
