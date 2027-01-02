import type { ComponentType, ReactNode, RefObject } from 'react'
import type {
  BooleanDescriptor,
  ColumnControl,
  SelectDescriptor,
} from '../effort-controls'
import type { ModelEsque } from '../providerIconUtils'
import type { TraitsSelection, TraitsSelectionInput } from '../traits'
import type { Picker } from '../use-picker'

/** One of a model's levels. */
export interface LevelRowProps {
  id: string
  label: string
  /** Shown on hover; the column is too narrow to print it under the label. */
  description?: string | undefined
  /** What must be known before picking it: printed under the label, for touch too. */
  note?: string | undefined
  /** How far up this level is, of how many. */
  bars?: { filled: number; count: number } | undefined
  selected: boolean
  /** The column's one tab stop: the selected level, else the first when none shows as selected. */
  tabStop: boolean
  isDefault?: boolean | undefined
  disabled?: boolean
  onPick: () => void
}

export interface ManageProps {
  onClose: () => void
  /** Whose models these are. */
  harness: string
  models: ReadonlyArray<ModelEsque>
  /** The starred ones among them, in the person's order. */
  starred: ReadonlyArray<{ model: ModelEsque; startsAt?: string | undefined }>
  onToggle: (slug: string) => void
  /** Puts it at this place among the starred ones, and stars it for that. */
  onPlace: (slug: string, to: number) => void
  onAddProvider?: (() => void) | undefined
}

/**
 * How the picker looks. A look draws, and calls what `usePicker` and the
 * traits hand it; it reads nothing and keeps nothing.
 */
export interface PickerLook {
  /** Which rows it wants of a harness's models. */
  list: {
    /** What it calls the starred models' own tab; null when it has none. */
    starred: string | null
    /** Up to this many a list is there whole. */
    short: number
    /** How many rows a longer one starts with. */
    first: number
    /** So many starred ones at most stand before the others; all without it. */
    stars?: number
    /** The models of one provider stand together, under its name. */
    byProvider?: boolean
  }
  /** What stands above and under the list's rows, in `--spacing` units. */
  chromeUnits: number
  classes: {
    /** The columns beside the levels, and by themselves. */
    docked: string
    alone: string
    /** All columns: the popup's one height. */
    body: string
    effort: string
    effortList: string
    /** Around what the console draws under the list: why it is locked, and what a harness needs first. */
    note: string
    notices: string
  }
  /** The search, the harnesses and the rows. */
  Columns: ComponentType<{ picker: Picker }>
  /** Over all columns, from what they mark themselves. */
  Line: ComponentType<{ within: RefObject<HTMLElement | null> }> | null
  EffortHeading: ComponentType<{ label: string; modelLabel: string | null }>
  /** The levels; none for a model that has none. */
  Levels: ComponentType<{
    label: string
    levels: ReadonlyArray<LevelRowProps>
    /** Why no level can be chosen now. */
    note: string | null
    /** The model has no other options either. */
    alone: boolean
  }>
  /** Which options stand in the column, beside the levels. */
  controlsOf: (
    selects: ReadonlyArray<SelectDescriptor>,
    toggles: ReadonlyArray<BooleanDescriptor>,
  ) => { effort: ColumnControl | null; others: ReadonlyArray<ColumnControl> }
  Options: ComponentType<{
    controls: ReadonlyArray<ColumnControl>
    traits: TraitsSelection
    /** The first one holds the column's tab stop: no level can. */
    tabStop: boolean
    underLevels: boolean
  }>
  /** Under everything: who serves the model and how it is paid, and the choice of a look. */
  LastLine: ComponentType<{
    children: ReactNode
    /** Opens `Manage`; absent for a look without one. */
    onManage?: (() => void) | undefined
  }>
  /** A dialog with every model of a harness and the person's order of stars. */
  Manage: ComponentType<ManageProps> | null
  /** A strip under all columns. */
  Footer: ComponentType<{ traits: TraitsSelectionInput }> | null
  /** What is different on a phone. */
  phone?: Partial<Omit<PickerLook, 'phone'>>
}

/**
 * What is known of a look before the picker is first opened: its `offer.ts`.
 * The look itself is its `index.tsx`, which loads with the open picker.
 */
export interface OfferedLook {
  id: string
  title: string
  description: string
  /** A few strokes for choosing it; they take the colour of the text. */
  Preview: ComponentType
  /** Its title when it opens as a sheet from below on a phone, not as a window at its button. */
  sheetOnPhone?: string
}
