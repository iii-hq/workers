import type { ComponentProps } from 'react'
import { Button } from './Button'

/** A sidebar's first action, across its header with the label at the start. */
export function SidebarLeadButton(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="flex-1 justify-start px-3" />
}
