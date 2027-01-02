'use client'

/*
 * shadcn/ui tooltip, style base-nova, as `npx shadcn add tooltip` writes it.
 * The one tooltip for the ADE and every worker UI (console-ui re-exports
 * these four). Keep it stock but for two things: `PortalScope` keeps a
 * worker's portalled tooltip under its `[data-iii-ui]` CSS scope, and a turn
 * of the wheel over an open tooltip closes it, so the list under it scrolls.
 *
 *   <Tooltip>
 *     <TooltipTrigger render={<Button … />} />
 *     <TooltipContent>Label <Kbd>⌘K</Kbd></TooltipContent>
 *   </Tooltip>
 */

import { Tooltip as TooltipPrimitive } from '@base-ui/react/tooltip'
import { createContext, type RefObject, useContext, useRef } from 'react'
import { PortalScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'
import { wheelLeaves } from '@/lib/wheel-leaves'

type Actions = RefObject<TooltipPrimitive.Root.Actions | null>

/** How its content closes a tooltip. */
const TooltipActions = createContext<Actions | undefined>(undefined)

function TooltipProvider({
  delay = 0,
  ...props
}: TooltipPrimitive.Provider.Props) {
  return (
    <TooltipPrimitive.Provider
      data-slot="tooltip-provider"
      delay={delay}
      {...props}
    />
  )
}

function Tooltip({ actionsRef, ...props }: TooltipPrimitive.Root.Props) {
  const ownActions: Actions = useRef(null)
  const actions = actionsRef ?? ownActions
  return (
    <TooltipActions value={actions}>
      <TooltipPrimitive.Root
        data-slot="tooltip"
        actionsRef={actions}
        {...props}
      />
    </TooltipActions>
  )
}

function TooltipTrigger({ ...props }: TooltipPrimitive.Trigger.Props) {
  return <TooltipPrimitive.Trigger data-slot="tooltip-trigger" {...props} />
}

function TooltipContent({
  className,
  side = 'top',
  sideOffset = 4,
  align = 'center',
  alignOffset = 0,
  onWheel,
  children,
  ...props
}: TooltipPrimitive.Popup.Props &
  Pick<
    TooltipPrimitive.Positioner.Props,
    'align' | 'alignOffset' | 'side' | 'sideOffset'
  >) {
  const actions = useContext(TooltipActions)
  return (
    <TooltipPrimitive.Portal>
      <PortalScope>
        <TooltipPrimitive.Positioner
          align={align}
          alignOffset={alignOffset}
          side={side}
          sideOffset={sideOffset}
          className="isolate z-50"
        >
          <TooltipPrimitive.Popup
            data-slot="tooltip-content"
            onWheel={(event) => {
              onWheel?.(event)
              if (wheelLeaves(event)) actions?.current?.close()
            }}
            className={cn(
              'z-50 inline-flex w-fit max-w-xs origin-(--transform-origin) items-center gap-1.5 rounded-md bg-popover px-3 py-1.5 text-xs text-popover-foreground shadow-floating ring-1 ring-popover-edge has-data-[slot=kbd]:pr-1.5 data-[side=bottom]:slide-in-from-top-2 data-[side=inline-end]:slide-in-from-left-2 data-[side=inline-start]:slide-in-from-right-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 **:data-[slot=kbd]:relative **:data-[slot=kbd]:isolate **:data-[slot=kbd]:z-50 **:data-[slot=kbd]:rounded-sm data-[state=delayed-open]:animate-in data-[state=delayed-open]:fade-in-0 data-[state=delayed-open]:zoom-in-95 data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95',
              className,
            )}
            {...props}
          >
            {children}
            {/* Beside the trigger, Base UI places the arrow on the trigger's
 middle (an inline top); never pin it to the card's own middle. */}
            <TooltipPrimitive.Arrow className="z-50 size-2.5 translate-y-[calc(-50%-2px)] rotate-45 rounded-[2px] bg-popover fill-popover data-[side=bottom]:top-1 data-[side=inline-end]:-left-1 data-[side=inline-end]:translate-y-0 data-[side=inline-start]:-right-1 data-[side=inline-start]:translate-y-0 data-[side=left]:-right-1 data-[side=left]:translate-y-0 data-[side=right]:-left-1 data-[side=right]:translate-y-0 data-[side=top]:-bottom-2.5" />
          </TooltipPrimitive.Popup>
        </TooltipPrimitive.Positioner>
      </PortalScope>
    </TooltipPrimitive.Portal>
  )
}

export { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger }
