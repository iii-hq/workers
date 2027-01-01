import type { ReactNode } from 'react'
import type { MenuSection } from '../../lexical/FlipMenu'
import type { RowText } from './RowInFull'

/** One row of a composer menu. */
export interface MenuItem {
  key: string
  /** What the row is, when `key` can be another one tomorrow. */
  id?: string
  section?: MenuSection
  row: ReactNode
  /** The row's words, to read in full when the row has no room for them. */
  text?: RowText
  /** What replaces the trigger; a function acts instead. */
  pick: string | (() => void)
  /** Listed, but not to be picked now; its row says why. */
  disabled?: boolean
  /** It makes the list longer, and the highlight goes to the first new row. */
  grows?: boolean
}

/** What a menu shows for the letters typed so far. */
export interface MenuContent {
  items: MenuItem[]
  title?: string
  /** How many rows there are, beside the title. */
  count?: number
  /** What the menu says about its list, or instead of one. */
  note?: string
  /** Enter means "pick" here, also before there are rows. */
  scoped?: boolean
  /**
   * How the first row fits what was typed, in a list of names. `name`: it has
   * the letters in its name, and Enter picks it. `close`: it is only similar,
   * so Enter is the message's until somebody has moved to a row.
   */
  fit?: 'name' | 'close'
}
