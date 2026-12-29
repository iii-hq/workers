/**
 * Keeps what somebody typed in a dialog from a stray click beside it: the
 * dialog's root holds the record, its popup listens, and an editor that isn't
 * a plain field reports for itself. What counts as typed is in
 * `packages/console-ui/typed-text.mjs`, shared with the worker pages.
 */
import { createTypedText, type TypedText } from '@iii-dev/console-ui/typed-text'
import {
  createContext,
  type FocusEvent,
  type FormEvent,
  useContext,
  useMemo,
  useState,
} from 'react'

const TypedTextContext = createContext<TypedText | null>(null)

export const TypedTextProvider = TypedTextContext.Provider

export function useTypedText(): TypedText {
  return useState(createTypedText)[0]
}

/**
 * What a dialog's popup listens to. React hands a dialog the events of the
 * dialogs and menus opened from it as well; only its own fields count.
 */
export function useTypedTextArea() {
  const typedText = useContext(TypedTextContext)
  return useMemo(
    () => ({
      onFocus: (event: FocusEvent<HTMLElement>) => {
        if (event.currentTarget.contains(event.target))
          typedText?.came(event.target)
      },
      onInput: (event: FormEvent<HTMLElement>) => {
        if (event.currentTarget.contains(event.target as Node))
          typedText?.typed(event.target)
      },
    }),
    [typedText],
  )
}

/**
 * For an editor that isn't a plain field (the code editor): call it with
 * whether the text differs from what the editor started with, and mark the
 * editor `data-reports-typed-text`.
 */
export function useReportTypedText(): (changed: boolean) => void {
  const typedText = useContext(TypedTextContext)
  const [editor] = useState(() => ({}))
  return useMemo(
    () => (changed: boolean) => typedText?.report(editor, changed),
    [typedText, editor],
  )
}
