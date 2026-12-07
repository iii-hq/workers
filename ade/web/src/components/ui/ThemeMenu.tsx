import { useState } from 'react'
import {
  DropdownMenu,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ChatMenuContent, ChatMenuRadioItem } from '@/components/ui/ChatMenu'
import { Hint } from '@/components/ui/Hint'
import { THEME_OPTIONS } from '@/components/ui/ThemeSwitch'
import type { ThemePreference } from '@/hooks/use-theme'
import { cn } from '@/lib/utils'

/** The menu's names for each theme, shorter than the switch's hints. */
const NAMES: Record<ThemePreference, string> = {
  light: 'Light',
  dark: 'Dark',
  system: 'System',
}

/**
 * The theme as one quiet icon button in the menu bar: it shows the theme in
 * force and opens Light, Dark and System. A theme is picked once in a while,
 * so it no longer holds a three-segment pill in the bar every minute.
 */
export function ThemeMenu({
  value,
  onChange,
  className,
}: {
  value: ThemePreference
  onChange: (next: ThemePreference) => void
  /** The trigger's look; the header passes its control recipe. */
  className?: string
}) {
  const [open, setOpen] = useState(false)
  const current =
    THEME_OPTIONS.find((option) => option.value === value) ?? THEME_OPTIONS[1]
  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <Hint label="Theme">
        <DropdownMenuTrigger
          aria-label={`Theme: ${NAMES[current.value]}`}
          render={
            <button
              type="button"
              className={cn(
                className,
                open && 'bg-surface-hover text-foreground',
              )}
            />
          }
        >
          <current.Icon
            className={cn('icon-motion size-4', current.motion)}
            aria-hidden
          />
        </DropdownMenuTrigger>
      </Hint>
      <ChatMenuContent align="end" sideOffset={8} className="min-w-40">
        <DropdownMenuGroup>
          <DropdownMenuLabel>Theme</DropdownMenuLabel>
          <DropdownMenuRadioGroup
            value={value}
            onValueChange={(next) => onChange(next as ThemePreference)}
          >
            {THEME_OPTIONS.map(({ value: option, Icon }) => (
              <ChatMenuRadioItem key={option} value={option}>
                <Icon aria-hidden />
                {NAMES[option]}
              </ChatMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
      </ChatMenuContent>
    </DropdownMenu>
  )
}
