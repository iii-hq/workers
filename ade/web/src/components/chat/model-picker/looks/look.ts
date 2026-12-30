import type { ComponentType, ReactNode, RefObject } from 'react'
import type {
  BooleanDescriptor,
  ColumnControl,
  SelectDescriptor,
} from '../effort-controls'
import type { TraitsSelection, TraitsSelectionInput } from '../traits'
import type { Picker } from '../use-picker'

/** One of a model's levels, as a radio in the column. */
export interface LevelRowProps {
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

/**
 * How the picker looks. A look draws, and calls what `usePicker` and the
 * traits hand it; it reads nothing and keeps nothing.
 */
export interface PickerLook {
  /** What it calls the starred models. */
  words: { starred: string }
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
    levels: string
    noLevels: string
  }
  /** The search, the harnesses and the rows. */
  Columns: ComponentType<{ picker: Picker }>
  /** Over all columns, from what they mark themselves. */
  Line: ComponentType<{ within: RefObject<HTMLElement | null> }> | null
  EffortHeading: ComponentType<{ label: string; modelLabel: string | null }>
  LevelRow: ComponentType<LevelRowProps>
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
  LastLine: ComponentType<{ children: ReactNode }>
  /** A strip under all columns. */
  Footer: ComponentType<{ traits: TraitsSelectionInput }> | null
}
