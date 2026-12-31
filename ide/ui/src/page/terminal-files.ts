import type { Host, SharedTerminalProps } from '@iii-dev/console-ui'
import { coderStatFiles } from './coder'

type TerminalFiles = NonNullable<SharedTerminalProps['files']>

/** Opens a file somebody clicked in a terminal, at its line. */
export type OpenTerminalFile = TerminalFiles['open']

/** The IDE page beside the chat, for a terminal that has no editor of its own. */
export function openFileInIde(host: Host, conversationId?: string | null): OpenTerminalFile | undefined {
  const { panels } = host
  if (!panels) return undefined
  return ({ path, line, column }) =>
    panels.open({
      pageId: 'ide',
      // Not the chat in use by then: the answer about the file took a moment.
      ...(conversationId ? { conversationId } : {}),
      context: { type: 'file', path, ...(line ? { line } : {}), ...(column ? { column } : {}) },
    })
}

/**
 * The files a terminal's output names. Whether one is there is asked of the same
 * function that opens it in the editor, so what the editor may not read is no
 * link here either; a folder isn't one. Only files in the terminal's own folder
 * are: for another one the IDE would move there, tabs and all.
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
    exists: async (path) => {
      const inside = `${folder().replace(/\/+$/, '')}/`
      if (!open() || !path.startsWith('/') || !path.startsWith(inside)) return false
      const [file] = await coderStatFiles(host, [path])
      return file?.success === true
    },
    open: (target) => open()?.(target),
  }
}
