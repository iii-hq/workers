// From T3 Code (MIT), see ade/NOTICE.
import { ChevronRight } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/shadcn/collapsible'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

/** A part of the summary that folds. */
export function Section({
  title,
  defaultOpen = true,
  actions,
  children,
}: {
  title: string
  defaultOpen?: boolean
  actions?: ReactNode
  children: ReactNode
}) {
  // It can open by itself later, but never closes under somebody who reads it.
  const [opened, setOpened] = useState(defaultOpen)
  if (defaultOpen && !opened) setOpened(true)
  const [chosen, setOpen] = useState<boolean | null>(null)
  const open = chosen ?? opened
  return (
    <Collapsible
      open={open}
      onOpenChange={setOpen}
      render={<section aria-label={title} />}
    >
      <div className="sticky top-0 z-10 flex items-center bg-panel pr-4">
        <CollapsibleTrigger
          render={<Pressable className="min-w-0 flex-1 text-left" />}
        >
          <span className="flex items-center gap-1.5 px-4 py-2.5 text-xs font-medium text-ink-faint hover:text-ink">
            {title}
            <ChevronRight
              aria-hidden
              className={cn(
                'size-4 transition-transform motion-reduce:transition-none',
                open && 'rotate-90',
              )}
            />
          </span>
        </CollapsibleTrigger>
        {open ? actions : null}
      </div>
      <CollapsibleContent>
        <div className="px-4 pb-4">{children}</div>
      </CollapsibleContent>
    </Collapsible>
  )
}

export function MetaRow({
  icon,
  label,
  children,
}: {
  icon: ReactNode
  label: string
  children: ReactNode
}) {
  return (
    <div className="grid min-h-6 min-w-0 grid-cols-[6.5rem_minmax(0,1fr)] items-center gap-2 text-xs">
      <span className="flex items-center gap-1.5 text-ink-faint [&_svg]:size-4">
        {icon}
        {label}
      </span>
      <span className="flex min-w-0 flex-wrap items-center gap-1.5">
        {children}
      </span>
    </div>
  )
}

export const None = () => <span className="text-ink-faint">None</span>
