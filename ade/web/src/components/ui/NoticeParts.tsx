import type { ComponentProps } from 'react'
import { FactList } from './FactCard'
import { CardHighlight } from './Surface'

/** The facts under a notice: rows further apart than a card's own list. */
export function NoticeFacts({
  tight = false,
  ...props
}: Omit<ComponentProps<typeof FactList>, 'className'> & {
  /** Many short rows, such as an error's technical details. */
  tight?: boolean
}) {
  return <FactList {...props} className={tight ? 'gap-y-1.5' : 'gap-y-2'} />
}

/** An inset with more than one part in it, such as memories and rules. */
export function NoticeSections(
  props: Omit<ComponentProps<typeof CardHighlight>, 'className' | 'padded'>,
) {
  return <CardHighlight {...props} padded className="flex flex-col gap-4" />
}
