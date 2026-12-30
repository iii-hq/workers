import type { ReactNode, RefObject } from 'react'
import type { ProviderInstanceEntry } from './instances'
import type { ModelOptionsByInstance } from './picker-rows'
import type { ProviderInstanceId } from './types'

export interface ModelPick {
  instanceId: ProviderInstanceId
  model: string
}

export interface PickerMemory {
  query: string
  /** A harness, or the starred ones' own tab. */
  tab: string
}

export interface ModelPickerContentProps {
  activeInstanceId: ProviderInstanceId
  model: string
  selectedModels?: ReadonlyArray<ModelPick>
  onToggleModel?: (instanceId: ProviderInstanceId, model: string) => void
  instanceEntries: ReadonlyArray<ProviderInstanceEntry>
  modelOptionsByInstance: ModelOptionsByInstance
  /** Harnesses whose list is still being read. */
  loadingInstanceIds?: ReadonlySet<ProviderInstanceId>
  /** `startsAt`: the level it is used at, by its name. */
  favorites: ReadonlyArray<ModelPick & { startsAt?: string }>
  /** What the person's chats ran on, the last one first. */
  usedLast?: ReadonlyArray<ModelPick>
  onToggleFavorite: (instanceId: ProviderInstanceId, model: string) => void
  /** Puts its star at this place among those of its harness; one without a star gets one. */
  onMoveFavorite?: (
    instanceId: ProviderInstanceId,
    model: string,
    to: number,
  ) => void
  /** Why this chat can't go to a harness that is ready; null when it can. */
  getInstanceDisabledReason?: (entry: ProviderInstanceEntry) => string | null
  getModelDisabledReason?: (
    instanceId: ProviderInstanceId,
    model: string,
  ) => string | null
  /** The one of all models at once, which stands under the list already. */
  reasonForAll?: string | null
  onRequestClose?: () => void
  onOpenProviderSetup?: (instanceId: ProviderInstanceId) => void
  onInstanceModelChange: (instanceId: ProviderInstanceId, model: string) => void
  /** Where it was before it moved to another frame, in the same visit. */
  memory?: RefObject<PickerMemory | null>
  /** What the search starts with, for a picker opened on some words. */
  initialQuery?: string
  /** The owning popup moves focus here when it opens (its `initialFocus`). */
  searchInputRef: RefObject<HTMLInputElement | null>
  /** Sits beside an effort column: fills the shared row, and stacks above it on narrow screens. */
  docked?: boolean
  /** Right at the end of the search text moves into the popup's effort column. */
  onFocusEffort?: () => void
  /** Closes the list column, inside the popup's fixed height. */
  listFooter?: ReactNode
  onAddProvider?: () => void
  /** The settings of one of iii's providers. */
  onConfigureProvider?: (providerId: string) => void
  /** The harness whose models are looked at now, or the starred ones' own tab. */
  onTabChange?: (tab: string) => void
}
