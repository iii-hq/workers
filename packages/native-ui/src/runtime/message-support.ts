/**
 * The code a message of the Chat needs (`message.ts`), installed by the
 * first `defineMessage` call: a bundle without messages carries none of it,
 * as with the widgets (`widget-support.ts`).
 */

import type { Instance } from '../app'
import type { MessageDeclaration } from '../message'

export interface MessageSupport {
  /** Checks what `defineApp({ messages })` was given, keeps it, and answers its declarations (throws on anything invalid). */
  declare(messages: readonly unknown[], appCatalog: number): MessageDeclaration[]
  /** Mounts one as instance `inst`; nothing when it isn't declared, which is reported. */
  mount(inst: number, id: string, given: unknown, surface: unknown): Instance | undefined
}

/** Set by `defineMessage`; empty in a bundle without messages. */
export const messageSupport: { current?: MessageSupport } = {}
