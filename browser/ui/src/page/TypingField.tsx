import { type RefObject, useRef } from 'react'
import { type Typed, typedByComposition, typedByInput } from './typed'

/** For a phone's Backspace to erase: Android reports none in an empty field. */
const FILLER = '\n\n'

function empty(field: HTMLTextAreaElement) {
  field.value = FILLER
  field.setSelectionRange(FILLER.length, FILLER.length)
}

interface TypingFieldProps {
  fieldRef: RefObject<HTMLTextAreaElement | null>
  /** A touch keyboard writes: a word reaches the page while it is composed. */
  touch: () => boolean
  onTyped: (typed: Typed) => void
  onFocusChange: (focused: boolean) => void
}

/** The live view's hidden text field, see `typed.ts`. Named keys and chords
 * are the surface's, which hears them bubble. The WebRTC view has its own
 * listeners (`stream-input.ts`) and doesn't use it. */
export function TypingField({ fieldRef, touch, onTyped, onFocusChange }: TypingFieldProps) {
  /** The composed word as the page has it; null outside a composition. */
  const composedRef = useRef<string | null>(null)
  const compose = (text: string) => {
    typedByComposition(composedRef.current ?? '', text).forEach(onTyped)
    composedRef.current = text
  }
  return (
    <textarea
      ref={fieldRef}
      className="br-ui-vp-typing"
      aria-label="type into the page"
      tabIndex={-1}
      defaultValue={FILLER}
      autoCapitalize="off"
      autoComplete="off"
      autoCorrect="off"
      spellCheck={false}
      onFocus={(e) => {
        empty(e.currentTarget)
        onFocusChange(true)
      }}
      onBlur={() => onFocusChange(false)}
      // Nothing of the person's is in here to copy.
      onCopy={(e) => e.preventDefault()}
      onCut={(e) => e.preventDefault()}
      onInput={(e) => {
        const { inputType, data } = e.nativeEvent as InputEvent
        if (composedRef.current !== null) {
          if (inputType === 'insertCompositionText' && touch()) compose(data ?? '')
          return
        }
        // Firefox reports a composition once more after its end.
        if (inputType !== 'insertCompositionText') typedByInput(inputType, data).forEach(onTyped)
        empty(e.currentTarget)
      }}
      onCompositionStart={() => {
        composedRef.current = ''
      }}
      onCompositionEnd={(e) => {
        compose(e.data)
        composedRef.current = null
        empty(e.currentTarget)
      }}
    />
  )
}
