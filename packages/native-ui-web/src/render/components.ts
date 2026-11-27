/** Every catalogue type's component, registered for NodeView (imported once by view.tsx). */
import { CHROME_COMPONENTS } from './chrome'
import { COLLECTIONS_COMPONENTS } from './collections'
import { CONTENT_COMPONENTS } from './content'
import { DATA_COMPONENTS } from './data'
import { INPUTS_COMPONENTS } from './inputs'
import { LAYOUT_COMPONENTS } from './layout'
import { register } from './node'
import { RICH_COMPONENTS } from './rich'

register({
  ...LAYOUT_COMPONENTS,
  ...CONTENT_COMPONENTS,
  ...INPUTS_COMPONENTS,
  ...COLLECTIONS_COMPONENTS,
  ...RICH_COMPONENTS,
  ...DATA_COMPONENTS,
  ...CHROME_COMPONENTS,
})
