/** What a channel is for, under its name: somebody's words, with their links and marks, on one line. */

import { Line } from './rich'
import { useScreen } from './screen'
import { wordsOf } from './telling'

/** The details have all of it. */
export function Topic({ text }: { text: string }) {
  const { people } = useScreen()
  return (
    <span className="tc-topic" dir="auto" title={wordsOf({ text, files: [] }, people)}>
      <Line text={text.replace(/\s+/g, ' ')} />
    </span>
  )
}
