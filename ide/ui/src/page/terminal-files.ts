import type { Host, SharedTerminalProps } from '@iii-dev/console-ui'
import { coderStat } from './coder'

type TerminalFiles = NonNullable<SharedTerminalProps['files']>

/** Opens a file somebody clicked in a terminal, at its line. */
export type OpenTerminalFile = TerminalFiles['open']

/** The IDE page beside the chat, for a terminal that has no editor of its own. */
export function openFileInIde(host: Host): OpenTerminalFile | undefined {
  const { panels } = host
  if (!panels) return undefined
  return ({ path, line, column }) =>
    panels.open({
      pageId: 'ide',
      context: { type: 'file', path, ...(line ? { line } : {}), ...(column ? { column } : {}) },
    })
}

/**
 * The files a terminal's output names. Whether one is there is asked of the same
 * function that opens it in the editor, so what the editor may not read is no
 * link here either; a folder isn't one.
 */
export function terminalFiles(
  host: Host,
  folder: () => string,
  open: () => OpenTerminalFile | undefined,
): TerminalFiles {
  return {
    get folder() {
      return folder()
    },
    exists: async (path) => open() !== undefined && (await coderStat(host, path)) != null,
    open: (target) => open()?.(target),
  }
}
