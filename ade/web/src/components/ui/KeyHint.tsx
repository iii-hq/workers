import type { Platform } from '@/lib/keybindings/bindings'
import { cn } from '@/lib/utils'
import { KeyCombo } from './KeyCombo'

const CAP = {
  /** Hairline boxes that read as labels, beside a quiet action. */
  outline:
    'h-5 min-w-5 rounded-sm border border-border bg-transparent px-1 font-inter text-meta font-medium text-muted-foreground shadow-none',
  /** The same caps inside a primary button, on its ink fill. */
  'on-primary':
    'h-5 min-w-5 rounded-sm bg-primary-foreground/15 px-1 font-inter text-meta font-medium text-primary-foreground shadow-none',
  /** On the picked row of a searched list (⌘K): the caps rise to full ink
   *  on the row's muted highlight, like a menu item's shortcut. */
  pick: 'h-5 min-w-5 rounded-sm border border-input bg-popover px-1 font-inter text-meta font-medium text-foreground shadow-xs',
  /** In the shortcuts sheet: a flat hairline box that reads as a label. */
  sheet:
    'h-6 min-w-6 rounded-md border border-border bg-muted px-1.5 font-inter text-meta font-medium text-foreground shadow-none',
} as const

/**
 * A shortcut shown inside a button or a footer (the Add folder picker): the
 * `KeyCombo` caps as flat labels rather than raised keys.
 */
export function KeyHint({
  binding,
  platform,
  tone = 'outline',
  digitRange,
  className,
}: {
  binding: string
  platform?: Platform
  tone?: keyof typeof CAP
  /** It stands for any of 1 to 9 (see `KeyCombo`). */
  digitRange?: boolean
  /** Layout only (a margin, shrink). */
  className?: string
}) {
  return (
    <KeyCombo
      binding={binding}
      platform={platform}
      digitRange={digitRange}
      className={cn('gap-0.5', className)}
      capClassName={CAP[tone]}
    />
  )
}
