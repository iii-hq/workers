import type { LookId } from '.'
import { look as classic } from './classic'
import { look as line } from './iii'
import type { PickerLook } from './look'
import { look as t3 } from './t3'

/** The looks themselves. Only the open picker imports this. */
export const DRAWN: Record<LookId, PickerLook> = { classic, iii: line, t3 }
