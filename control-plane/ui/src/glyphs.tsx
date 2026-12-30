import {
  Bot,
  Box,
  Clock,
  Cloud,
  Globe,
  type LucideIcon,
  Network,
  Server,
  SquareTerminal,
  Workflow,
} from '@iii-workers/icons'
import type { GlyphName } from './model'

const GLYPHS: Record<GlyphName, LucideIcon> = {
  agent: Bot,
  workflow: Workflow,
  shell: SquareTerminal,
  browser: Globe,
  worker: Server,
  schedule: Clock,
  port: Network,
  other: Box,
}

export function glyphIcon(name: GlyphName): LucideIcon {
  return GLYPHS[name]
}

export { Cloud }

/** Glyph size inside a tile or on the map: drawn data, below the 16 px of an application icon. */
export const TILE_GLYPH = 12
