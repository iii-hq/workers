import { ContextMenu as ContextMenuPrimitive } from '@base-ui/react/context-menu'

/*
 * The menu of a right-click or a long press, at the pointer. Its content and
 * items are the dropdown menu's: Base UI builds both on one menu.
 */
function ContextMenu({ ...props }: ContextMenuPrimitive.Root.Props) {
  return <ContextMenuPrimitive.Root data-slot="context-menu" {...props} />
}

function ContextMenuTrigger({ ...props }: ContextMenuPrimitive.Trigger.Props) {
  return (
    <ContextMenuPrimitive.Trigger data-slot="context-menu-trigger" {...props} />
  )
}

export { ContextMenu, ContextMenuTrigger }
