import uiClasses from '@iii-dev/console-ui/ui-classes'
import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'
import { Pressable } from './Pressable'

/**
 * A tree row's trailing icon action (remove, copy, pin, more), drawn with
 * the tree recipe. `touch` keeps the 48px coarse-pointer target, for the
 * one action per row that survives on touch.
 */
export function TreeItemAction({
  touch = false,
  className,
  ...props
}: ComponentProps<typeof Pressable> & { touch?: boolean }) {
  return (
    <Pressable
      className={cn(
        uiClasses.treeItemAction,
        touch && 'pointer-coarse:min-h-12 pointer-coarse:min-w-12',
        className,
      )}
      {...props}
    />
  )
}
