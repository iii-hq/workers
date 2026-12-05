/**
 * The catalogue's thumbnails: src/generated/thumbs.json, which scripts/build-examples.mjs writes by running
 * thumbs/app.tsx in the SDK's test host. Each catalogue type has a scene as a tree in named form, drawn on the
 * site by NativeUiStill (the web port's components, no VM).
 */

import type { NodeView } from '@iii-dev/native-ui-web/host'
import generated from '../generated/thumbs.json'

export interface ThumbData {
  /** `page`: the tree is a page's root, drawn as a whole window scaled down; `inline`: a piece at its size. */
  place: 'page' | 'inline'
  tree: NodeView
}

const data = generated as unknown as { clock: number; thumbs: Record<string, ThumbData> }

/** The time the scenes' timestamps were written against: the site moves them by the time since. */
export const THUMB_CLOCK: number = data.clock

export function thumbOf(type: string): ThumbData | undefined {
  return data.thumbs[type]
}

export function thumbTypes(): string[] {
  return Object.keys(data.thumbs)
}
