import {
  HISTORY_PUSH_TAG,
  type LexicalEditor,
  SKIP_DOM_SELECTION_TAG,
} from 'lexical'
import { type RefObject, useCallback, useLayoutEffect, useState } from 'react'
import { type DraftPrompt, keepPrompt, readPrompt } from '@/lib/prompt-words'
import { $setPromptPrefix } from './lexical/prompt-prefix'

const NO_WORDS: readonly string[] = []

/**
 * What the model's words do in the classic composer's draft. `readPromptWords`
 * looks again after `text` changed; typing renders nothing unless the answer
 * is another one.
 */
export function useDraftPrompt(
  editor: RefObject<LexicalEditor | null>,
  text: RefObject<string>,
  words: readonly string[] = NO_WORDS,
): { prompt: DraftPrompt; readPromptWords: () => void } {
  const [state, setState] = useState(
    () => readPrompt(text.current, words).state,
  )
  const readPromptWords = useCallback(() => {
    const next = readPrompt(text.current, words).state
    setState((before) => keepPrompt(before, next))
  }, [text, words])
  useLayoutEffect(readPromptWords, [readPromptWords])
  const setPrefix = (word: string | null) =>
    editor.current?.update(() => $setPromptPrefix(word, words), {
      // One undo step, and the open picker keeps the focus.
      tag: [HISTORY_PUSH_TAG, SKIP_DOM_SELECTION_TAG],
    })
  return { prompt: { ...state, setPrefix }, readPromptWords }
}
