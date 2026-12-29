import type { HarnessEntry } from '@/lib/harnesses'
import type { ModelId, ThinkingLevel } from '@/types/chat'

/** Every harness, the chat's own among them, and whether the chat can run
 *  there, for a picker that chooses one too. */
export interface HarnessChoice {
  entries: HarnessEntry[]
  /** Why this chat can't run there now; null when it can. */
  reasonFor: (entry: HarnessEntry) => string | null
  /** What a pick in another harness does to this chat, where it can move. */
  note: string | null
  /**
   * Run the chat there, on `model` (null: whatever that harness starts on).
   * `asks` when a question comes first, which the picker makes room for.
   */
  onPick: (
    entry: HarnessEntry,
    model: ModelId | null,
    effort: ThinkingLevel,
  ) => { asks: boolean }
  /** The picker opened: read the catalogue again. */
  onOpen: () => void
}

/** A choice that stores no model, first in the list (a worker's form). */
export interface ModelPickerAutomatic {
  label: string
  onSelect: () => void
}

/** One of several models that are asked together. */
export interface ChosenModel {
  harness: string
  model: ModelId
  entry: HarnessEntry
  name: string
  /** The effort it starts at; absent for a model without levels. */
  level?: string
}
