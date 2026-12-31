import { SquareTerminal } from '@iii-workers/icons'
import type { ContextMenuItem } from './ContextMenu'

/** "Open in terminal" for a folder's menu; no row where the page offers no terminal. */
export function openInTerminalItems(
  openTerminal: ((dir: string) => void) | undefined,
  dir: string,
): ContextMenuItem[] {
  if (!openTerminal) return []
  return [{ id: 'terminal', label: 'Open in terminal', icon: <SquareTerminal />, onSelect: () => openTerminal(dir) }]
}
