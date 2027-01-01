/** What the types of `defineWidget` ask for; only `tsc` reads this. */
import { defineWidget, type WidgetSize } from '@iii-dev/native-ui'

const one = { title: 'A', icon: 'box', view: () => null }
const context = { of: 'demo::of' }

defineWidget({ ...one, sizes: ['M'] })
defineWidget({ ...one, places: ['context'], context, text: () => 'x' })
defineWidget({ ...one, places: ['dashboard', 'context'], context, text: () => 'x', sizes: ['M'] })
// @ts-expect-error a cell needs a size
defineWidget({ ...one })
// @ts-expect-error what stands beside a conversation needs its words
defineWidget({ ...one, places: ['context'], context })

// What an app reads off `defineWidget` for a function of its own, as iii Cloud's does: never undefined.
export const first = (sizes: Parameters<typeof defineWidget>[0]['sizes']): WidgetSize => sizes[0]
