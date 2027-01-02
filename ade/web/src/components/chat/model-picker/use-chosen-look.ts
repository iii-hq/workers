import { useLookFrame } from '@/lib/model-picker-look'
import { DRAWN } from './looks/drawn'
import type { PickerLook } from './looks/look'

/** The chosen look itself, for whoever draws a part of the open picker. */
export function useChosenLook() {
  const { id, isPhone, sheet } = useLookFrame()
  const drawn = DRAWN[id]
  const look: PickerLook =
    isPhone && drawn.phone ? { ...drawn, ...drawn.phone } : drawn
  return { id, look, isSheet: sheet !== undefined }
}
