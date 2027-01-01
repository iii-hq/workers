import { directedParts } from '@/lib/markdown-text-direction'
import { textDirection } from '@/lib/text-direction'

/**
 * A title's words, for a box that has `dir={textDirection(title)}`: a path or
 * an option in a title that runs from the right keeps its own order.
 */
export function TitleText({ title }: { title: string }) {
  if (textDirection(title) !== 'rtl') return title
  return directedParts(title).map(({ text, leftToRight }, index) =>
    leftToRight ? (
      // biome-ignore lint/suspicious/noArrayIndexKey: parts of one title, in order
      <bdi key={index} dir="ltr">
        {text}
      </bdi>
    ) : (
      text
    ),
  )
}
