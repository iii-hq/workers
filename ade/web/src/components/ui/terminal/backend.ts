import type { TerminalFindResult, TerminalFindStep } from './finder'
import type { GhosttyTheme } from './src/core'
import type { GhosttyTerminalFont } from './src/surface'
import type { TerminalKey } from './touch-keys'

/**
 * What `SharedTerminal` drives, whichever engine is behind it: the Ghostty
 * surface when its WebAssembly starts, the xterm fallback when it can't. The
 * component keeps the output, size and focus a caller asks for before a backend
 * exists and replays them once one does, so a backend never has to buffer.
 */
export interface TerminalBackend {
  /** `replayed`: the program wrote it earlier, and its queries were answered
      then. They get no answer now. */
  write(text: string, replayed?: boolean): void
  /** The shared PTY grid, or null to draw everything that fits. */
  setGrid(grid: { cols: number; rows: number } | null): void
  focus(): void
  /** Sends a key as the program wants it now (an arrow depends on its mode). */
  press(key: TerminalKey): void
  /** Sends the word an on-screen keyboard still holds back. To be called before
      `press`, or the key would overtake what was typed before it. */
  commit(): void
  /** Text as if pasted: in brackets where the program asked for them. */
  paste(text: string): void
  setTheme(theme: GhosttyTheme): void
  setFont(font: GhosttyTerminalFont): void
  /** Clears the screen and scrollback: a replay that starts over. */
  reset(): void
  scrollToBottom(): void
  /** Whether the viewport sits at the newest output. */
  isAtBottom(): boolean
  /** The marked text, wrapped lines joined; '' without a mark. */
  getSelection(): string
  /** Absent where a finger marks nothing. */
  clearSelection?(): void
  /** Searches the scrollback and the screen; absent where the engine can't. */
  find?(query: string, step: TerminalFindStep): TerminalFindResult
  /** Ends the search: the match is no longer marked. */
  endFind?(): void
  /** Ends the backend for good. */
  dispose(): void
}
