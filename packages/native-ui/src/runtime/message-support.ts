/**
 * The code a message of the Chat needs (`message.ts`), installed by the
 * first `defineMessage` call: a bundle without messages carries none of it,
 * as with the widgets (`widget-support.ts`).
 */

import type { Instance } from '../app'
import type { MessageDeclaration } from '../message'
import type { WidgetDeclaration, WidgetDefinition } from '../widget'

export interface MessageSupport {
  /** Checks what `defineApp({ messages })` was given, keeps it, and answers its declarations (throws on anything invalid). */
  declare(messages: readonly unknown[], appCatalog: number): MessageDeclaration[]
}

/** Mounts what a conversation shows as instance `inst`; nothing when it isn't declared, which is reported. */
export type Mount = (
  inst: number,
  id: string,
  given: unknown,
  surface: unknown,
  widget: { def: WidgetDefinition<any, any>; decl: WidgetDeclaration } | undefined,
) => Instance | undefined

/** By the surface's kind: `message` with the first `defineMessage`, `context` with the first widget that stands there. */
export const mounts: Record<string, Mount | undefined> = {}

/** Set by `defineMessage`; empty in a bundle without messages. */
export const messageSupport: { current?: MessageSupport } = {}
