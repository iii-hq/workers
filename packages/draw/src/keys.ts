/** The keys while drawing. `physicalLetter`, `shortcutKey` and the letters V, R and D are T3 Code's. */
/*! From T3 Code (https://github.com/pingdotgg/t3code, commit 77d75577866), MIT License,
    Copyright (c) 2026 T3 Tools Inc.; see packages/draw/NOTICE. */

export interface MarkKeyEvent {
  key: string
  code?: string
  metaKey: boolean
  ctrlKey: boolean
  altKey: boolean
  shiftKey: boolean
  isComposing?: boolean
  keyCode?: number
  getModifierState?(key: string): boolean
}

// Latin layouts (Dvorak, AZERTY), punctuation and dead keys keep what they type; only a layout
// with no Latin letter on the key (Russian, Greek, Hebrew) is read by the key's position.
function physicalLetter(event: MarkKeyEvent): string | undefined {
  return /^[\p{L}\p{M}]+$/u.test(event.key) && !/\p{Script=Latin}/u.test(event.key)
    ? event.code?.match(/^Key([A-Z])$/)?.[1]?.toLowerCase()
    : undefined
}

function shortcutKey(event: MarkKeyEvent): string | null {
  // AltGr text must stay text even when the browser omits Ctrl and Alt.
  if (event.getModifierState?.('AltGraph') && !/^[a-z0-9]$/i.test(event.key)) return null
  return physicalLetter(event) ?? event.key.toLowerCase()
}

/** The letter for each tool that has one. */
export type ToolKeys<Tool extends string> = Readonly<Record<string, Tool>>

export type MarkKeyAction<Tool extends string> = { tool: Tool } | 'undo' | 'redo' | 'end'

/** What a key does while drawing, or null for one that is not ours. */
export function markKeyAction<Tool extends string>(
  event: MarkKeyEvent,
  mac: boolean,
  tools: ToolKeys<Tool>,
): MarkKeyAction<Tool> | null {
  if (event.isComposing || event.keyCode === 229) return null
  const mod = mac ? event.metaKey : event.ctrlKey
  const otherMod = mac ? event.ctrlKey : event.metaKey
  const key = shortcutKey(event)
  if (key === 'z' && mod && !otherMod && !event.altKey) return event.shiftKey ? 'redo' : 'undo'
  if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return null
  if (key === 'escape') return 'end'
  return key !== null && Object.hasOwn(tools, key) ? { tool: tools[key]! } : null
}

/** Whether keys typed at `target` are text (a note, the chat beside). */
export function isWriting(target: unknown): boolean {
  const element = target as { tagName?: string; isContentEditable?: boolean } | null
  return /^(input|textarea|select)$/i.test(element?.tagName ?? '') || element?.isContentEditable === true
}

export const isMac = () => /mac|iphone|ipad/i.test(globalThis.navigator?.platform ?? '')
