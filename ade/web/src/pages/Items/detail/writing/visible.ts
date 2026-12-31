import { undrawnIn } from '@/lib/markdown'
import { readableMarkdown, withoutComments } from '../readable-markdown'

function withoutUndrawn(source: string): string {
  let text = ''
  let at = 0
  for (const [start, end] of undrawnIn(source)) {
    text += source.slice(at, start)
    at = end
  }
  return text + source.slice(at)
}

/** Only what somebody sees who reads it on the page. */
export const visibleMarkdown = (source: string): string =>
  withoutUndrawn(readableMarkdown(source))

/** Has parts that are drawn nowhere, such as the marks by which bots find theirs. */
export function hidesParts(source: string): boolean {
  const text = withoutComments(source)
  return text !== source || undrawnIn(text).length > 0
}
