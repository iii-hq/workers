/**
 * Every catalogue type's component, by type name. view.tsx registers them for NodeView by name (an import
 * used for its value, so a bundler that trusts `sideEffects` keeps it).
 */
import { CHROME_COMPONENTS } from './chrome'
import { COLLECTIONS_COMPONENTS } from './collections'
import { CONTENT_COMPONENTS } from './content'
import { COUNT_COMPONENTS } from './count'
import { DATA_COMPONENTS } from './data'
import { FIELD_COMPONENTS } from './field'
import { HEAT_COMPONENTS } from './heat'
import { INPUTS_COMPONENTS } from './inputs'
import { LAYOUT_COMPONENTS } from './layout'
import type { NodeComponent } from './node'
import { PAGE_COMPONENTS } from './page'
import { PARTS_COMPONENTS } from './parts'
import { PIECES_COMPONENTS } from './pieces'
import { RICH_COMPONENTS } from './rich'
import { SENTENCE_COMPONENTS } from './sentence'
import { SURFACE_COMPONENTS } from './surface'
import { TIMELINE_COMPONENTS } from './timeline'

/** The catalogue's types this host draws, by name. */
export const ALL_COMPONENTS: Record<string, NodeComponent> = {
  ...LAYOUT_COMPONENTS,
  ...CONTENT_COMPONENTS,
  ...INPUTS_COMPONENTS,
  ...FIELD_COMPONENTS,
  ...COLLECTIONS_COMPONENTS,
  ...RICH_COMPONENTS,
  ...DATA_COMPONENTS,
  ...CHROME_COMPONENTS,
  ...PAGE_COMPONENTS,
  ...PIECES_COMPONENTS,
  ...SURFACE_COMPONENTS,
  ...PARTS_COMPONENTS,
  ...TIMELINE_COMPONENTS,
  ...HEAT_COMPONENTS,
  ...COUNT_COMPONENTS,
  ...SENTENCE_COMPONENTS,
}
