/**
 * The pages and rows of the "Add project" screen.
 *
 * Taken from T3 Code (apps/web/src/components/CommandPalette.logic.ts at
 * 5a09406d4c, https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: only this screen's pages, so every row is an action and stays in the
 * palette, and a page can come back with what was typed.
 */
import type { ReactNode } from 'react'
import {
  type FilesystemBrowseEntry,
  filterFilesystemBrowseEntries,
} from './filesystem'
import {
  type AddProjectCloneFlow,
  addProjectRemoteSourceLabel,
  addProjectRemoteSourcePathHint,
} from './operations'

export const ITEM_ICON_CLASS = 'size-4 text-ink-faint'

export interface CommandPaletteActionItem {
  readonly kind: 'action'
  readonly value: string
  readonly searchTerms: readonly string[]
  readonly title: string
  readonly description?: string
  readonly icon: ReactNode
  readonly disabled?: boolean
  readonly titleTrailingContent?: ReactNode
  /** iii: a button beside the row, which can be pressed on a disabled one too. */
  readonly action?: ReactNode
  readonly run: () => Promise<void>
  /** Set on toggle rows; exposed to assistive technology as `aria-checked`. */
  readonly checked?: boolean
}

export interface CommandPaletteGroup {
  readonly value: string
  readonly label: string
  readonly items: readonly CommandPaletteActionItem[]
}

export type AddProjectStep = 'sources' | 'local' | 'clone' | 'new' | 'folder'

export interface CommandPaletteView {
  readonly step: AddProjectStep
  readonly initialQuery?: string
}

interface CommandPaletteSearchState {
  readonly query: string
  readonly views: ReadonlyArray<{
    readonly view: CommandPaletteView
    readonly parentQuery: string
  }>
}

export function reduceCommandPaletteSearchState(
  state: CommandPaletteSearchState,
  action:
    | { readonly type: 'query'; readonly query: string }
    | {
        readonly type: 'push'
        readonly view: CommandPaletteView
        /** iii: what was typed there before, instead of the first text. */
        readonly query?: string
      }
    | { readonly type: 'back' },
): CommandPaletteSearchState {
  switch (action.type) {
    case 'query':
      return { ...state, query: action.query }
    case 'push':
      return {
        query: action.query ?? action.view.initialQuery ?? '',
        views: [
          ...state.views,
          { view: action.view, parentQuery: state.query },
        ],
      }
    case 'back': {
      const parent = state.views.at(-1)
      return parent
        ? { query: parent.parentQuery, views: state.views.slice(0, -1) }
        : state
    }
  }
}

export function findHighlightedCommandPaletteItem(
  groups: readonly CommandPaletteGroup[],
  highlightedItemValue: string | null,
): CommandPaletteActionItem | null {
  if (highlightedItemValue === null) return null
  for (const group of groups) {
    for (const item of group.items) {
      if (item.value === highlightedItemValue && !item.disabled) return item
    }
  }
  return null
}

/** Every word of `query` is in the row's name or its search terms. */
export function filterCommandPaletteGroups(
  groups: readonly CommandPaletteGroup[],
  query: string,
): readonly CommandPaletteGroup[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return groups
  return groups.flatMap((group) => {
    const items = group.items.filter((item) => {
      const text = [item.title, ...item.searchTerms].join(' ').toLowerCase()
      return words.every((word) => text.includes(word))
    })
    return items.length > 0 ? [{ ...group, items }] : []
  })
}

export function buildBrowseGroups(input: {
  browseEntries: readonly FilesystemBrowseEntry[]
  browseQuery: string
  canBrowseUp: boolean
  upIcon: ReactNode
  directoryIcon: ReactNode
  browseUp: () => void | Promise<void>
  browseTo: (name: string) => void | Promise<void>
}): CommandPaletteGroup[] {
  const items: CommandPaletteActionItem[] = []

  if (input.canBrowseUp) {
    items.push({
      kind: 'action',
      value: 'browse:up',
      searchTerms: [input.browseQuery, '..'],
      title: '..',
      icon: input.upIcon,
      run: async () => {
        await input.browseUp()
      },
    })
  }

  for (const entry of input.browseEntries) {
    items.push({
      kind: 'action',
      value: `browse:${entry.fullPath}`,
      searchTerms: [input.browseQuery, entry.fullPath, entry.name],
      title: entry.name,
      icon: input.directoryIcon,
      run: async () => {
        await input.browseTo(entry.name)
      },
    })
  }

  return items.length > 0
    ? [{ value: 'directories', label: 'Directories', items }]
    : []
}

export function filterPinnedBrowseEntries(input: {
  browseEntries: readonly FilesystemBrowseEntry[]
  filterQuery: string
  pinnedDirectoryName: string
}): ReturnType<typeof filterFilesystemBrowseEntries> {
  const visibleFilterQuery =
    input.filterQuery === input.pinnedDirectoryName ? '' : input.filterQuery
  const { visibleEntries } = filterFilesystemBrowseEntries(
    input.browseEntries,
    visibleFilterQuery,
  )
  const normalizedFilterQuery = input.filterQuery.normalize('NFC')
  const exactEntry =
    input.filterQuery.length > 0
      ? (input.browseEntries.find(
          (entry) => entry.name === input.filterQuery,
        ) ??
        input.browseEntries.find(
          (entry) => entry.name.normalize('NFC') === normalizedFilterQuery,
        ) ??
        null)
      : null
  return { visibleEntries, exactEntry }
}

export function remoteProjectInputPlaceholder(
  flow: AddProjectCloneFlow | null,
): string | null {
  if (!flow || flow.step === 'confirm') return null
  if (flow.source === 'url') return 'Enter Git clone URL'
  return `Enter ${addProjectRemoteSourceLabel(flow.source)} repository (${addProjectRemoteSourcePathHint(flow.source)})`
}
