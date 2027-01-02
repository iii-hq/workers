import type { OfferedLook } from '../look'
import { Preview } from './Preview'

/** The console's own: a search, the starred models, and the effort as a slider. */
export const CLASSIC = {
  id: 'classic',
  title: 'Classic',
  description: 'Your starred models, and the effort as a slider',
  Preview,
  sheetOnPhone: 'Model',
} as const satisfies OfferedLook
