/**
 * The widget code `defineApp` and a widget's mount need (`widget.ts`),
 * installed by the first `defineWidget` call. `app.ts` reaches it only
 * through this slot, so a bundle that never calls `defineWidget` carries no
 * widget code and no icon list: an app without widgets is as small as it
 * was before catalogue 4.
 */

import type { Context } from 'solid-js'
import type { Instance } from '../app'
import type { JsonObject } from '../types'
import type { WidgetDeclaration, WidgetDefinition, WidgetHandle, WidgetSize, WidgetSurface } from '../widget'

export interface WidgetSupport {
  declaration(id: string, w: WidgetDefinition, appCatalog: number): WidgetDeclaration
  resolveParams(decl: WidgetDeclaration, given: unknown): JsonObject
  maxOf(decl: WidgetDeclaration, key: string, size: WidgetSize): number
  readSurface(value: unknown, fallback: WidgetSize): WidgetSurface
  /** Mounts one in the Context of a conversation, as instance `inst`. */
  mountContext(
    inst: number,
    widget: { def: WidgetDefinition<any, any>; decl: WidgetDeclaration },
    given: unknown,
    surface: unknown,
  ): Instance
  context: Context<WidgetHandle<any, any> | undefined>
}

/** Set by `defineWidget`; empty in a bundle without widgets. */
export const widgetSupport: { current?: WidgetSupport } = {}
