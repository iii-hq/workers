import type { DeclaredContainer } from './compose-api'
import { interruptionSentences } from './interruptions'
import { inPlaceVersion } from './model'

type Pin = { package: string; version: string }
export type Change =
  | { operation: 'restart' | 'stop'; workers: string[] }
  | {
      operation: 'set-versions'
      workers: string[]
      versions: Record<string, Pin>
    }

export type Pending = {
  id: string
  request: Change
  since_ms: number
  phase: 'waiting' | 'running' | 'failed'
  error: string | null
  counts: {
    chats: number
    waiting: number
    commands: number
    terminals: number
    unread: boolean
  } | null
}

/** A delayed update pins the releases in this question, including older ones. */
export function pinUpdate(
  names: string[],
  packages: readonly DeclaredContainer[],
  target: (name: string) => string | null,
): Change | undefined {
  const entries: [string, Pin][] = []
  for (const name of names) {
    const declared = packages.find((c) => c.name === name)
    const version = target(name)
    if (
      !declared ||
      !inPlaceVersion(declared) ||
      !version ||
      !/^\d+\.\d+\.\d+(?:[-+][\w.+-]+)?$/.test(version)
    )
      return
    entries.push([name, { package: declared.ref, version }])
  }
  if (!entries.length) return
  return {
    operation: 'set-versions',
    workers: names,
    versions: Object.fromEntries(entries),
  }
}

export function pins(change: Change): string {
  return change.operation === 'set-versions'
    ? change.workers
        .map((name) => `${name} ${change.versions[name].version}`)
        .join(', ')
    : ''
}

const words = {
  restart: ['Restarts', 'Restarting', 'Restart now'],
  stop: ['Stops', 'Stopping', 'Stop now'],
  'set-versions': ['Updates', 'Updating', 'Update now'],
} as const

export function pendingText({ request, phase, counts, error }: Pending) {
  const [verb, running, now] = words[request.operation]
  const names =
    pins(request) ||
    (request.workers.length === 1 ? request.workers[0] : 'all workers')
  if (phase === 'failed')
    return { text: `${running} ${names} failed. ${error ?? ''}`, now }
  if (phase === 'running') return { text: `${running} now. ${names}`, now }
  if (!counts)
    return {
      text: `Checking chats before ${running.toLowerCase()} ${names}.`,
      now,
    }
  const { chats, waiting, commands, terminals, unread } = counts
  const lines = [
    chats
      ? `${verb} ${names} when ${chats === 1 ? '1 chat is' : `${chats} chats are`} done.`
      : `${verb} ${names} once the checks are clear.`,
  ]
  if (waiting)
    lines.push(
      chats === 1
        ? 'It waits for your answer.'
        : `${waiting} of them ${waiting === 1 ? 'waits' : 'wait'} for your answer.`,
    )
  if (unread) lines.push("Couldn't check everything. Will check again.")
  lines.push(
    ...interruptionSentences(
      { chats: [], commands, terminals },
      request.operation === 'stop',
    ),
  )
  return { text: lines.join(' '), now }
}
