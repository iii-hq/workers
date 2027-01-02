import type { OfferedLook } from '../look'
import { Preview } from './Preview'

/** Columns by space, what is chosen by weight, one line through it. */
export const LINE = {
  id: 'iii',
  title: 'Line',
  description: 'One line through harness, model and effort',
  Preview,
} as const satisfies OfferedLook
