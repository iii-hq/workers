/* From T3 Code (https://github.com/pingdotgg/t3code, commit c97991e97859), MIT,
   Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. */
/* The parts the question panel uses, on iii's tokens. */
import { mergeProps } from '@base-ui/react/merge-props'
import { useRender } from '@base-ui/react/use-render'
import { ChevronDown, X } from '@iii-workers/icons'
import type { ComponentProps } from 'react'
import { ScrollArea } from '@/components/shadcn/scroll-area'
import { cn } from '@/lib/utils'
import { IconButton } from './IconButton'
import './ComposerBanner.css'

function Root({ className, ...props }: ComponentProps<'section'>) {
  return (
    <section
      data-slot="composer-banner"
      className={cn('composer-banner min-w-0 font-inter text-sm', className)}
      {...props}
    />
  )
}

function Row({ className, render, ...props }: useRender.ComponentProps<'div'>) {
  const rowProps = {
    'data-composer-banner-row': 'true',
    className: cn(
      'flex min-h-control-touch w-full min-w-0 items-center gap-1 text-start @2xl:min-h-control-md',
      '[&:is(button)]:rounded-lg [&:is(button)]:hover:bg-surface-hover [&:is(button)]:focus-visible:ring-inset',
      className,
    ),
  }
  return useRender({
    defaultTagName: 'div',
    render,
    props: mergeProps<'div'>(rowProps, props),
  })
}

function Content({ className, ...props }: ComponentProps<'span'>) {
  return (
    <span
      data-slot="composer-banner-content"
      className={cn('flex min-w-0 flex-1 items-center gap-1 ps-3', className)}
      {...props}
    />
  )
}

function Separator() {
  return (
    <span aria-hidden className="mx-1 flex-none text-ink-ghost">
      ·
    </span>
  )
}

function Actions({ className, ...props }: ComponentProps<'span'>) {
  return (
    <span
      data-slot="composer-banner-actions"
      className={cn('flex flex-none items-center justify-end', className)}
      {...props}
    />
  )
}

function Scroll({
  className,
  children,
  ...props
}: ComponentProps<typeof ScrollArea>) {
  return (
    <ScrollArea
      className={cn(
        '[&>[data-slot=scroll-area-viewport]]:max-h-[min(24rem,40dvh)]',
        className,
      )}
      {...props}
    >
      {children}
    </ScrollArea>
  )
}

/** Stacked `Scroll` regions that share the height of one. */
function ScrollGroup({ className, ...props }: ComponentProps<'div'>) {
  return (
    <div
      className={cn(
        'flex max-h-[min(24rem,40dvh)] flex-col [&_[data-slot=scroll-area]]:flex [&_[data-slot=scroll-area]]:min-h-0 [&_[data-slot=scroll-area]]:flex-col',
        className,
      )}
      {...props}
    />
  )
}

function Count({ className, ...props }: ComponentProps<'span'>) {
  return (
    <span
      className={cn(
        'inline-flex min-w-6 flex-none justify-center font-medium text-ink-faint tabular-nums',
        className,
      )}
      {...props}
    />
  )
}

function Body({ className, ...props }: ComponentProps<'div'>) {
  return <div className={cn('min-w-0 px-3 pb-1', className)} {...props} />
}

function ToggleIcon({ expanded }: { expanded: boolean }) {
  return (
    <span
      aria-hidden
      className="flex size-control-xs items-center justify-center text-ink-faint"
    >
      <ChevronDown className={cn('size-3.5', !expanded && 'rotate-180')} />
    </span>
  )
}

function Dismiss({ className, ...props }: ComponentProps<typeof IconButton>) {
  return (
    <IconButton
      className={cn('size-control-touch @2xl:size-control-sm', className)}
      tooltipSide="top"
      {...props}
    >
      <X aria-hidden className="size-3.5" />
    </IconButton>
  )
}

export const ComposerBanner = {
  Root,
  Row,
  Content,
  Separator,
  Actions,
  Scroll,
  ScrollGroup,
  Count,
  Body,
  ToggleIcon,
  Dismiss,
}
