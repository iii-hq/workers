import type { OfferedLook } from '../look'
import { Preview } from './Preview'

/** T3 Code's: a rail of logos, a tick beside what is chosen, speed at the foot. */
export const T3 = {
  id: 't3',
  title: 'T3 Code',
  description: 'A rail of logos and ticks',
  Preview,
} as const satisfies OfferedLook
