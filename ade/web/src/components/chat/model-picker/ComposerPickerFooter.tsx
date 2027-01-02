import type { TraitsSelectionInput } from './traits'
import { useChosenLook } from './use-chosen-look'

/** The strip under all columns, in a look that has one. */
export function ComposerPickerFooter(props: {
  traits: TraitsSelectionInput | null
}) {
  const { Footer } = useChosenLook().look
  return Footer && props.traits ? <Footer traits={props.traits} /> : null
}
