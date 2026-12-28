import { definitionsIn } from '@/lib/markdown'
import { readableMarkdown, withoutComments } from '../readable-markdown'

function withoutDefinitions(source: string): string {
  let text = ''
  let at = 0
  for (const [start, end] of definitionsIn(source)) {
    text += source.slice(at, start)
    at = end
  }
  return text + source.slice(at)
}

/** Only what somebody sees who reads it on the page. */
export const visibleMarkdown = (source: string): string =>
  withoutDefinitions(readableMarkdown(source))

/** Has parts that are drawn nowhere, such as the marks by which bots find theirs. */
export function hidesParts(source: string): boolean {
  const text = withoutComments(source)
  return text !== source || definitionsIn(text).length > 0
}
