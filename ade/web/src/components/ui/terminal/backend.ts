import type { GhosttyTheme } from './src/core'
import type { GhosttyTerminalFont } from './src/surface'

/**
 * What `SharedTerminal` drives, whichever engine is behind it: the Ghostty
 * surface when its WebAssembly starts, the xterm fallback when it can't. The
 * component keeps the output, size and focus a caller asks for before a backend
 * exists and replays them once one does, so a backend never has to buffer.
 */
export interface TerminalBackend {
  write(text: string): void
  /** The shared PTY grid, or null to draw everything that fits. */
  setGrid(grid: { cols: number; rows: number } | null): void
  focus(): void
  setTheme(theme: GhosttyTheme): void
  setFont(font: GhosttyTerminalFont): void
  /** Clears the screen and scrollback: a replay that starts over. */
  reset(): void
  scrollToBottom(): void
  /** Whether the viewport sits at the newest output. */
  isAtBottom(): boolean
  /** The marked text, wrapped lines joined; '' without a mark. */
  getSelection(): string
  /** Ends the backend for good. */
  dispose(): void
}
