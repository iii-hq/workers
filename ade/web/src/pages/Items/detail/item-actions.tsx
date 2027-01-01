import { createContext, type ReactNode, use } from 'react'
import type { ItemAnswer } from '../types'

/** The item on the screen, for everything that shows a part of it. */
export interface ItemActions {
  worker: string
  /** With the commit the person sees. */
  answer: ItemAnswer
  /** What people call the service. */
  service: string
  /** The commit or the base has changed since; it isn't loaded yet. */
  moved: 'head' | 'base' | null
}

const ItemActionsContext = createContext<ItemActions | null>(null)

export function useItemActions(): ItemActions {
  const actions = use(ItemActionsContext)
  if (!actions) throw new Error('Outside of an item')
  return actions
}

export function ItemActionsProvider({
  children,
  ...value
}: ItemActions & { children: ReactNode }) {
  return <ItemActionsContext value={value}>{children}</ItemActionsContext>
}
