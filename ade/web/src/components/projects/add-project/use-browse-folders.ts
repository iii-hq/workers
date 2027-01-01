/**
 * The folder the field names: what is in it, and going from one to the next.
 *
 * Taken from T3 Code (`OpenCommandPaletteDialog` in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: the IDE worker lists the folders, and without it a path can still be typed.
 */
import {
  filterFilesystemBrowseEntries,
  getFilesystemBrowsePath,
} from './filesystem'
import { prefetchBrowsePath, useFolderListing } from './folder-listing'
import {
  appendBrowsePathSegment,
  getBrowseDirectoryPath,
  hasTrailingPathSeparator,
  isExplicitRelativeProjectPath,
} from './paths'
import type { AddProject } from './use-add-project'
import type { AddProjectHost } from './use-add-project-views'

const NO_ENTRIES: never[] = []

export function useBrowseFolders(
  { canBrowse, currentProjectCwd }: AddProjectHost,
  flow: AddProject,
) {
  const { query } = flow
  const isFolderStep = flow.step === 'local'
  const platform = flow.folders?.platform ?? ''
  const browsePath = getFilesystemBrowsePath(query, platform, isFolderStep)
  const { isBrowsing } = browsePath
  const relativePathNeedsActiveProject =
    isFolderStep &&
    isExplicitRelativeProjectPath(query.trim()) &&
    currentProjectCwd === null
  const hasBrowseTarget =
    isBrowsing &&
    browsePath.directoryPath.length > 0 &&
    !relativePathNeedsActiveProject
  const listing = useFolderListing(
    canBrowse && hasBrowseTarget ? browsePath.directoryPath : null,
    currentProjectCwd,
    flow.folders,
  )
  const browseEntries = listing.result?.entries ?? NO_ENTRIES
  const { visibleEntries: visibleBrowseEntries, exactEntry: exactBrowseEntry } =
    filterFilesystemBrowseEntries(browseEntries, browsePath.filterQuery)

  const goTo = (pendingItemValue: string | null, nextQuery: string) =>
    flow.runBrowseNavigation(
      pendingItemValue,
      () =>
        flow.folders && canBrowse
          ? prefetchBrowsePath(
              getBrowseDirectoryPath(nextQuery),
              currentProjectCwd,
              flow.folders,
            )
          : Promise.resolve(),
      () => flow.advance(nextQuery),
    )
  const browseTo = (name: string): Promise<void> => {
    const entry = visibleBrowseEntries.find((each) => each.name === name)
    return goTo(
      entry ? `browse:${entry.fullPath}` : null,
      appendBrowsePathSegment(browsePath.directoryPath, name),
    )
  }
  const browseUp = async (): Promise<void> => {
    if (browsePath.parentPath === null) return
    await goTo('browse:up', browsePath.parentPath)
  }
  const resolvedAddProjectPath = hasTrailingPathSeparator(query)
    ? (listing.result?.parentPath ?? query.trim())
    : (exactBrowseEntry?.fullPath ?? query.trim())

  return {
    isFolderStep,
    browsePath,
    isBrowsing,
    relativePathNeedsActiveProject,
    hasBrowseTarget,
    listing,
    visibleBrowseEntries,
    exactBrowseEntry,
    browseTo,
    browseUp,
    resolvedAddProjectPath,
  }
}
