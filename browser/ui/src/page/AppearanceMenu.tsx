/**
 * "Appearance" in the ⋮ menu: what this tab's pages are told about light and
 * dark. The choice is the tab's, so every viewer sees the same one checked.
 */

import {
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from '@iii-dev/console-ui'
import { useId } from 'react'
import { APPEARANCE_HINT, APPEARANCE_LABELS } from '../lib/appearance'
import { APPEARANCES, type BrowserAppearance } from '../lib/browser'

export function AppearanceMenu({
  value,
  onChange,
}: {
  value: BrowserAppearance
  onChange: (appearance: BrowserAppearance) => void
}) {
  const hint = useId()
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>Appearance</DropdownMenuSubTrigger>
      <DropdownMenuSubContent className="br-ui-submenu">
        <DropdownMenuRadioGroup
          value={value}
          aria-label="Appearance"
          aria-describedby={hint}
          onValueChange={(next) => {
            const picked = APPEARANCES.find((appearance) => appearance === next)
            if (picked && picked !== value) onChange(picked)
          }}
        >
          {APPEARANCES.map((appearance) => (
            <DropdownMenuRadioItem key={appearance} value={appearance} closeOnClick>
              {APPEARANCE_LABELS[appearance]}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {/* A note, not a DropdownMenuLabel: that one names a group. */}
        <p id={hint} className="br-ui-menu-note">
          {APPEARANCE_HINT}
        </p>
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}
