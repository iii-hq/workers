import { Popover as PopoverPrimitive } from '@base-ui/react/popover'
import type * as React from 'react'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import { PortalScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'

// viewport: phone chrome — in the phone layout a popover is a bottom sheet, like a
// menu (`dropdown-menu.tsx`). Callers change nothing.

function Popover({ ...props }: PopoverPrimitive.Root.Props) {
  return <PopoverPrimitive.Root data-slot="popover" {...props} />
}

function PopoverTrigger({ ...props }: PopoverPrimitive.Trigger.Props) {
  return <PopoverPrimitive.Trigger data-slot="popover-trigger" {...props} />
}

function PopoverContent({
  className,
  align = 'center',
  alignOffset = 0,
  side = 'bottom',
  sideOffset = 4,
  anchor,
  collisionPadding,
  sticky,
  keepMounted,
  ...props
}: PopoverPrimitive.Popup.Props &
  Pick<
    PopoverPrimitive.Positioner.Props,
    | 'align'
    | 'alignOffset'
    | 'side'
    | 'sideOffset'
    | 'anchor'
    | 'collisionPadding'
    | 'sticky'
  > &
  Pick<PopoverPrimitive.Portal.Props, 'keepMounted'>) {
  return (
    <PopoverPrimitive.Portal keepMounted={keepMounted}>
      {/* A worker's popover stays under its `[data-iii-ui]` CSS scope. */}
      <PortalScope>
        <PopoverPrimitive.Backdrop
          data-slot="popover-overlay"
          className="iii-ui-motion-sheet-overlay fixed inset-0 z-50 bg-scrim sm:hidden"
        />
        <PopoverPrimitive.Positioner
          align={align}
          alignOffset={alignOffset}
          side={side}
          sideOffset={sideOffset}
          anchor={anchor}
          collisionPadding={collisionPadding}
          sticky={sticky}
          className="isolate z-50 max-sm:fixed! max-sm:inset-x-0! max-sm:top-auto! max-sm:bottom-0! max-sm:transform-none!"
        >
          <PopoverPrimitive.Popup
            data-slot="popover-content"
            className={cn(
              NEUTRAL_SURFACE,
              'z-50 flex w-72 origin-(--transform-origin) flex-col gap-2.5 rounded-lg bg-popover p-2.5 font-inter text-sm text-popover-foreground shadow-floating ring-1 ring-popover-edge outline-hidden duration-100 data-[side=bottom]:slide-in-from-top-2 data-[side=inline-end]:slide-in-from-left-2 data-[side=inline-start]:slide-in-from-right-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95',
              'max-sm:phone-sheet max-sm:max-h-[85dvh] max-sm:mx-auto max-sm:w-full max-sm:max-w-140 max-sm:min-w-0 max-sm:overflow-y-auto max-sm:text-base',
              className,
            )}
            {...props}
          />
        </PopoverPrimitive.Positioner>
      </PortalScope>
    </PopoverPrimitive.Portal>
  )
}

function PopoverHeader({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="popover-header"
      className={cn('flex flex-col gap-0.5 text-sm', className)}
      {...props}
    />
  )
}

function PopoverTitle({ className, ...props }: PopoverPrimitive.Title.Props) {
  return (
    <PopoverPrimitive.Title
      data-slot="popover-title"
      className={cn('font-medium', className)}
      {...props}
    />
  )
}

function PopoverDescription({
  className,
  ...props
}: PopoverPrimitive.Description.Props) {
  return (
    <PopoverPrimitive.Description
      data-slot="popover-description"
      className={cn('text-muted-foreground', className)}
      {...props}
    />
  )
}

export {
  Popover,
  PopoverContent,
  PopoverDescription,
  PopoverHeader,
  PopoverTitle,
  PopoverTrigger,
}
