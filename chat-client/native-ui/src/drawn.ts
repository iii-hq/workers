/** What the iii app draws that older ones do not. Each page that uses it has another way for those. */
import { drawsCatalog, type IconName } from '@iii-dev/native-ui'

/** The field for messages, what lies over a page, the buttons under a pointer, and colours of our own. */
export const draws13 = () => drawsCatalog(13)

/** An icon that came with it, and the one that stands for it before. */
export const newIcon = (name: IconName, before: IconName): IconName => (draws13() ? name : before)
