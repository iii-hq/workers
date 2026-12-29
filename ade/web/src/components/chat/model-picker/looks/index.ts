import type { PickerLookId } from '@/lib/model-picker-look'
import { III_LOOK } from './iii'
import type { PickerLook } from './look'
import { T3_LOOK } from './t3'

export const LOOKS: Record<PickerLookId, PickerLook> = {
  iii: III_LOOK,
  t3: T3_LOOK,
}
