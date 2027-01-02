/**
 * What stands in a field and where the person writes in it. An older app's field does not say where that is: there it
 * is the end, and what is put in goes there.
 */
import { batch, createSignal, type MessageText, type TextRange } from '@iii-dev/native-ui'
import { newLine, unmarked, type Written } from '../../ui/src/format'
import { draws13 } from './drawn'

export function useCaret(text: () => string, change: (text: string) => void) {
  const [caret, setCaret] = createSignal<TextRange>([0, 0])
  /** What was put in, with the caret: the app places it once. */
  const [put, setPut] = createSignal<MessageText>({ text: '' })
  /** The text that the caret is in. Another one came from elsewhere, and is written on at its end. */
  let known = ''

  const written = (): Written => {
    const now = text()
    const [from, to] = draws13() && now === known ? caret() : [now.length, now.length]
    return { text: now, from, to }
  }
  const write = ({ text: next, from, to }: Written) => {
    known = next
    batch(() => {
      setCaret([from, to])
      setPut({ text: next, caret: [from, to] })
      if (next !== text()) change(next)
    })
  }
  /** Puts words in where one writes, in place of what is selected. `apart`: with a space before them. */
  const insert = (words: string, apart = false) => {
    const { text: now, from, to } = written()
    const before = now.slice(0, from)
    const upTo = `${before}${apart && /\S$/.test(before) ? ' ' : ''}${words}`
    write({ text: upTo + now.slice(to), from: upTo.length, to: upTo.length })
  }
  /** What the field of catalogue 13 said. */
  const typed = (next: string, at: TextRange) => {
    const was = written()
    const isLine = next.length === was.text.length + 1 && next[at[0] - 1] === '\n' && at[0] === was.from + 1
    const isBack = next.length === was.text.length - 1 && at[0] === was.from - 1
    known = next
    batch(() => {
      setCaret(at)
      if (next !== was.text) change(next)
    })
    // A list goes on with the next line, and a mark with nothing in it goes with its first half.
    const better = was.from !== was.to ? null : isLine ? newLine(was) : isBack ? unmarked(was) : null
    if (better) write(better)
  }
  const value = () => (put().text === text() ? put() : text())
  return { written, write, insert, typed, value }
}
