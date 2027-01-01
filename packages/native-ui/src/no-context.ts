/**
 * What build.mjs puts in the place of `context.ts` in the bundle of a worker
 * that has no widget in the Context of a conversation: nothing, and a word
 * when there is one, for the build to begin again with the real module.
 */

import type { WidgetDefinition } from './widget'

export function contextDeclaration(_id: string, w: WidgetDefinition): undefined {
  if (w.places || w.context || w.text) throw new Error('no-context')
}
