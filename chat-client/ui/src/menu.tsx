/** The menus of the page, all of one look. On a phone they come up from its lower edge, where the finger is. */

import { DropdownMenuContent, DropdownMenuSubContent } from '@iii-dev/console-ui'
import type { ComponentProps } from 'react'
import { useScreen } from './screen'

/** The class of what comes up from the lower edge, on a phone. */
export const useSheet = () => {
  const { narrow } = useScreen()
  return narrow && matchMedia('(pointer: coarse)').matches ? 'tc-menu--sheet' : null
}

const looks = (...names: (string | null | undefined)[]) => names.filter(Boolean).join(' ')

export function Menu({ className, ...rest }: ComponentProps<typeof DropdownMenuContent>) {
  return <DropdownMenuContent {...rest} className={looks('tc-menu', useSheet(), className)} />
}

/** What an entry of one opens beside it. */
export function SubMenu({ className, ...rest }: ComponentProps<typeof DropdownMenuSubContent>) {
  return <DropdownMenuSubContent {...rest} className={looks('tc-menu tc-menu--sub', useSheet(), className)} />
}
