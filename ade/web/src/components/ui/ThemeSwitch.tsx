import { type LucideIcon, Monitor, Moon, Sun } from '@iii-workers/icons'
import { type CSSProperties, type KeyboardEvent, useState } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import type { ThemePreference } from '@/hooks/use-theme'
import { cn } from '@/lib/utils'

export const THEME_OPTIONS: ReadonlyArray<{
  value: ThemePreference
  label: string
  Icon: LucideIcon
  /** The glyph's hover gesture (`icon-motion.css`). */
  motion: string
}> = [
  {
    value: 'light',
    label: 'Light theme',
    Icon: Sun,
    motion: 'icon-motion--sun',
  },
  {
    value: 'system',
    label: 'Follow the system theme',
    Icon: Monitor,
    motion: 'icon-motion--monitor',
  },
  {
    value: 'dark',
    label: 'Dark theme',
    Icon: Moon,
    motion: 'icon-motion--moon',
  },
]

/** One segment, in pixels: the pill is 32px tall with a 2px inset. */
const SEGMENT = 28

interface ThemeSwitchProps {
  value: ThemePreference
  onChange: (next: ThemePreference) => void
  className?: string
}

/**
 * The theme as a three-way pill — sun, monitor, moon — with one raised
 * disc that slides to the chosen segment. Stroke glyphs, like every other
 * icon in the chrome. A radio group to assistive tech: arrow keys move the
 * choice, and each segment names the theme it picks.
 */
export function ThemeSwitch({ value, onChange, className }: ThemeSwitchProps) {
  const index = Math.max(
    0,
    THEME_OPTIONS.findIndex((option) => option.value === value),
  )
  // The checked glyph pops once when the user changes the theme, not when
  // the switch mounts with a theme already chosen.
  const [touched, setTouched] = useState(false)
  const choose = (next: ThemePreference) => {
    if (next !== value) setTouched(true)
    onChange(next)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step =
      event.key === 'ArrowRight' || event.key === 'ArrowDown'
        ? 1
        : event.key === 'ArrowLeft' || event.key === 'ArrowUp'
          ? -1
          : 0
    if (step === 0) return
    event.preventDefault()
    const next =
      THEME_OPTIONS[
        (index + step + THEME_OPTIONS.length) % THEME_OPTIONS.length
      ]
    choose(next.value)
    event.currentTarget
      .querySelector<HTMLButtonElement>(`[data-value="${next.value}"]`)
      ?.focus()
  }

  return (
    <div
      role="radiogroup"
      aria-label="Theme"
      onKeyDown={onKeyDown}
      className={cn(
        'relative inline-flex h-8 shrink-0 items-center rounded-full border border-input bg-secondary px-1 py-0.5 inset-shadow-2xs dark:bg-card',
        className,
      )}
    >
      {/* The disc: one element that slides, so the change reads as a move
 rather than two segments swapping. */}
      <span
        aria-hidden
        data-keeps-moving=""
        className="absolute top-0.75 left-1.5 size-6 translate-x-(--thumb-x) rounded-full bg-card shadow-sm transition-transform duration-(--motion-duration-control) ease-(--motion-ease-standard) dark:bg-surface-hover"
        style={{ '--thumb-x': `${index * SEGMENT}px` } as CSSProperties}
      />
      {THEME_OPTIONS.map(({ value: option, label, Icon, motion }) => {
        const checked = option === value
        return (
          <Tooltip key={option}>
            <TooltipTrigger
              render={
                // biome-ignore lint/a11y/useSemanticElements: a native radio cannot carry the glyph, the sliding disc or the roving tabindex this pill uses
                <button
                  type="button"
                  role="radio"
                  aria-checked={checked}
                  aria-label={label}
                  data-value={option}
                  data-pop={checked && touched ? '' : undefined}
                  tabIndex={checked ? 0 : -1}
                  onClick={() => choose(option)}
                  className={cn(
                    'icon-host relative z-10 flex size-7 items-center justify-center rounded-full transition-colors duration-(--motion-duration-control) focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50',
                    checked
                      ? 'text-foreground '
                      : 'text-muted-foreground hover:text-foreground  ',
                  )}
                >
                  <Icon
                    className={cn('icon-motion size-4', motion)}
                    strokeWidth={1.75}
                    aria-hidden
                  />
                </button>
              }
            />
            <TooltipContent side="bottom">{label}</TooltipContent>
          </Tooltip>
        )
      })}
    </div>
  )
}
