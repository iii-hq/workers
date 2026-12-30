import { usePickerLook } from '@/lib/model-picker-look'
import { LOOKS } from './looks'
import type { TraitsSelectionInput } from './traits'

/** The strip under all columns, in a look that has one. */
export function ComposerPickerFooter(props: {
  traits: TraitsSelectionInput | null
}) {
  const { Footer } = LOOKS[usePickerLook()]
  return Footer && props.traits ? <Footer traits={props.traits} /> : null
}
