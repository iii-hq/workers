import { useEffect } from 'react'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import { registerPageCommands } from '@/lib/page-commands'
import { partCommands } from '@/lib/parts/part-commands'
import { styleKind } from '@/lib/style/style-kind'
import { OWN_STYLE } from '@/lib/style/styles'
import { usePart } from './use-part-choices'

/** The style to come back to from iii's own, on this visit. */
let last: string | null = null

/** The way back to iii's own look, and from there to the style before it.
 *  Answers whether there was one to switch to. */
export function swapStyle(): boolean {
  const { asked, offers } = styleKind.view()
  if (asked !== OWN_STYLE) {
    last = asked
    styleKind.choose(OWN_STYLE)
    return true
  }
  if (!offers.some(({ key }) => key === last)) return false
  styleKind.choose(last)
  return true
}

/**
 * The ways to another style that need nothing a style can draw: the palette's
 * rows, and the key, heard at the window before anything on the page. Mounted
 * once, by `App`.
 */
export function useStyleSwitch(): void {
  const { offers } = usePart(styleKind)
  useEffect(
    () =>
      registerPageCommands({
        pageId: 'chat',
        source: 'worker',
        commands: partCommands(
          styleKind,
          {
            id: 'style',
            label: 'Style',
            detail: 'How everything is drawn',
            keywords: ['look', 'design', 'appearance', 'switch'],
          },
          offers,
        ),
      }),
    [offers],
  )
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.repeat || !matchesKeybinding('app.ownStyle', event)) return
      // With no other style the press goes on to the page.
      if (!swapStyle()) return
      event.preventDefault()
      event.stopImmediatePropagation()
    }
    window.addEventListener('keydown', onKeyDown, { capture: true })
    return () =>
      window.removeEventListener('keydown', onKeyDown, { capture: true })
  }, [])
}
