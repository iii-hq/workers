import type { JsonValue } from '@iii-dev/console-ui'
import { joinPath } from './coder'
import { expandHome } from './paths'

export type ShellPanelContext =
  | {
      type: 'change-diff'
      changeId: string
      path: string
      canViewFile: boolean
    }
  /** Open a file; `line`..`endLine` (1-based) selects the referenced lines.
      `homePath` (`~/…`) is the one that is meant; `path` then is only for an
      IDE from before it. `turn`: what that turn of that chat changed in the
      file; the file itself where this page can't show it. */
  | {
      type: 'file'
      path: string
      homePath?: string
      line?: number
      endLine?: number
      column?: number
      turn?: { sessionId: string; turnId: string }
    }
  /** Open a terminal on the directory an agent worked in, ready for its CLI. */
  | { type: 'agent-terminal'; cwd: string; command: string }
  /** Browse `cwd` with the source-control view showing its changes. */
  | { type: 'source-control'; cwd: string }
  /** Browse `cwd` and show commit `sha` in the Git window's log. */
  | { type: 'commit'; cwd: string; sha: string }
  /** Open the New worker dialog (the palette's "New worker"). */
  | { type: 'new-worker' }

/** The file `context` means, `home` being the worker's home folder. Null when
    that is needed and not known: `path` would be another file. */
export function contextFilePath(
  { path, homePath }: Extract<ShellPanelContext, { type: 'file' }>,
  home: string | null | undefined,
): string | null {
  return homePath === undefined ? path : expandHome(homePath, home)
}

function asRecord(value: JsonValue): Record<string, JsonValue> | null {
  return value !== null && typeof value === 'object' && !Array.isArray(value) ? value : null
}

/** Accept only positive, exactly representable one-based coordinates. */
function asLine(value: JsonValue | undefined): number | undefined {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 1 ? value : undefined
}

/** Parse an untrusted panel-open payload, dropping unsupported or invalid coordinates. */
export function parseShellPanelContext(value: JsonValue): ShellPanelContext | null {
  const record = asRecord(value)
  if (!record) return null
  // An agent terminal is a directory, not a file: the pane it opens is a PTY
  // rooted there, and the CLI is what the user drives inside it.
  if (record.type === 'agent-terminal' && typeof record.cwd === 'string' && record.cwd !== '') {
    return {
      type: 'agent-terminal',
      cwd: record.cwd,
      command: typeof record.command === 'string' ? record.command : '',
    }
  }
  if (record.type === 'source-control' && typeof record.cwd === 'string' && record.cwd !== '') {
    return { type: 'source-control', cwd: record.cwd }
  }
  if (
    record.type === 'commit' &&
    typeof record.cwd === 'string' &&
    record.cwd !== '' &&
    typeof record.sha === 'string' &&
    /^[0-9a-f]{4,64}$/i.test(record.sha)
  ) {
    return { type: 'commit', cwd: record.cwd, sha: record.sha }
  }
  if (record.type === 'new-worker') return { type: 'new-worker' }
  if (typeof record.path !== 'string' || record.path === '') {
    return null
  }
  if (record.type === 'file') {
    const line = asLine(record.line)
    const turn = asRecord(record.turn ?? null)
    const column = line === undefined ? undefined : asLine(record.column)
    const end = line === undefined ? undefined : asLine(record.endLine)
    const endLine = line !== undefined && end !== undefined && end >= line ? end : undefined
    return {
      type: 'file',
      path: record.path,
      ...(typeof record.homePath === 'string' && record.homePath.startsWith('~/') ? { homePath: record.homePath } : {}),
      ...(line !== undefined ? { line } : {}),
      ...(endLine !== undefined ? { endLine } : {}),
      ...(column !== undefined ? { column } : {}),
      ...(typeof turn?.sessionId === 'string' && typeof turn.turnId === 'string'
        ? { turn: { sessionId: turn.sessionId, turnId: turn.turnId } }
        : {}),
    }
  }
  if (record.type === 'change-diff' && typeof record.changeId === 'string' && record.changeId !== '') {
    return {
      type: 'change-diff',
      changeId: record.changeId,
      path: record.path,
      canViewFile: record.canViewFile === true,
    }
  }
  return null
}

/** The file a tab shows, as the context that opens it. `path` is relative to
    `root`, except for a file outside it. */
export function shownFileContext(root: string, path: string): JsonValue {
  return { type: 'file', path: path.startsWith('/') ? path : joinPath(root, path) }
}
