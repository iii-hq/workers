/**
 * "Add project" as a page of the command palette.
 *
 * Taken from T3 Code (`OpenCommandPaletteDialog` in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: without T3's "Open in Finder", which its desktop app has.
 */
import { CornerLeftUp, Folder } from '@iii-workers/icons'
import { type Ref, useEffect, useId, useImperativeHandle, useRef } from 'react'
import { useMediaQuery } from '@/hooks/use-media-query'
import { hasAccountClones } from '@/lib/backend/account-clones'
import { tildePath } from '@/lib/backend/projects'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import {
  buildAccountGroups,
  buildAddProjectSourceGroups,
  buildExistingGroups,
  buildNewProjectGroups,
  buildRepositoryGroups,
} from './add-project-groups'
import {
  CommandPaletteSubmitButton,
  NewProjectSummary,
} from './CommandPaletteAddProject'
import {
  CommandPaletteContent,
  type CommandPaletteContentHandle,
  type PaletteKeyEvent,
} from './CommandPaletteContent'
import { repositorySearchText } from './clone-url'
import { getFilesystemBrowseTabCompletion } from './filesystem'
import {
  addProjectRemoteSourceLabel,
  getNewProjectPathPreview,
} from './operations'
import {
  buildBrowseGroups,
  type CommandPaletteActionItem,
  type CommandPaletteGroup,
  filterCommandPaletteGroups,
  findHighlightedCommandPaletteItem,
  ITEM_ICON_CLASS,
  remoteProjectInputPlaceholder,
} from './palette-logic'
import { hasTrailingPathSeparator, resolvePastedPath } from './paths'
import { useAddProject } from './use-add-project'
import type { AddProjectHost } from './use-add-project-views'
import { useBrowseFolders } from './use-browse-folders'
import { useProjectSources } from './use-project-sources'
import { useRepositorySearch } from './use-repository-lists'

export interface AddProjectPageHandle {
  /** What Escape does: back to the page before, or to the search. */
  back: () => void
}

export function AddProjectPage({
  ref,
  source: wanted,
  ...host
}: AddProjectHost & {
  ref?: Ref<AddProjectPageHandle>
  /** The `id` of the source to begin at; the list if it can't be chosen. */
  source?: string
}) {
  const phone = useMediaQuery('(max-width: 639px)')
  const { sources, lists } = useProjectSources(host.capabilities)
  const start = sources.find(({ id, ready }) => ready && id === wanted)
  const flow = useAddProject(host, start?.id ?? null)
  const { query, step, cloneSource, highlighted, popView } = flow
  const { capabilities: caps, canBrowse } = host
  useImperativeHandle(ref, () => ({ back: popView }))
  const field = useRef<CommandPaletteContentHandle>(null)
  const { pageKey } = flow
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new page begins with the caret at the end of its text.
  useEffect(() => field.current?.caretToEnd(), [pageKey])

  const folder = useBrowseFolders(host, flow)
  const { isFolderStep, isBrowsing, listing } = folder
  const { relativePathNeedsActiveProject, hasBrowseTarget, browsePath } = folder
  const { visibleBrowseEntries, exactBrowseEntry, browseTo, browseUp } = folder

  /* ── what is submitted ── */

  const submit = (): void => {
    if (step === 'new') void flow.submitNewProject()
    else if (cloneSource) void flow.submitRepository(hosts, byAddress, account)
    else if (relativePathNeedsActiveProject) return
    else if (isFolderStep)
      void flow.submitBrowseFolder(folder.resolvedAddProjectPath)
  }

  /* ── rows ── */

  const chosen = sources.find(({ id }) => id === cloneSource)
  const byAddress = chosen?.byAddress ?? false
  const source = byAddress
    ? undefined
    : caps.repositorySources.find(({ worker }) => worker === cloneSource)
  // Its own repositories say where the service is.
  const hosts = [
    ...new Set(
      (source ? (lists[source.worker]?.repositories ?? []) : []).map(
        ({ url }) => new URL(url).hostname,
      ),
    ),
  ]
  // Words or `acme/web`, not addresses.
  const searchText = source
    ? repositorySearchText(source.worker, query, hosts)
    : null
  const found = useRepositorySearch(source, searchText ?? '')
  const list = source ? lists[source.worker] : undefined
  /** Nobody signed in to the service means no account to use. */
  const canUseAccount =
    source !== undefined &&
    caps.cloneWithAccount &&
    hasAccountClones(source.worker) &&
    !list?.signIn
  const account = canUseAccount && flow.withAccount ? source.worker : null

  const groups = ((): readonly CommandPaletteGroup[] => {
    if (step === 'sources')
      return filterCommandPaletteGroups(
        buildAddProjectSourceGroups({
          sources,
          openWorkerSetup: host.openWorkerSetup,
          startNewProject: flow.startNewProject,
          startAddProjectBrowse: flow.startAddProjectBrowse,
          startAddProjectClone: flow.startAddProjectClone,
        }),
        query,
      )
    if (step === 'new')
      return buildNewProjectGroups({
        showExistingProjectSources: popView,
      })
    if (flow.existingRepository)
      return buildExistingGroups({
        existing: flow.existingRepository,
        projects: host.projects,
        openRepositoryProject: flow.openRepositoryProject,
        cloneSecondCopy: flow.cloneSecondCopy,
      })
    if (cloneSource)
      return source
        ? buildRepositoryGroups({
            source,
            list,
            found,
            query: searchText ?? query,
            chooseRepository: (repository) =>
              flow.chooseRepository(repository, account),
          }).concat(
            canUseAccount
              ? buildAccountGroups({
                  service: addProjectRemoteSourceLabel(source.worker),
                  isUsed: flow.withAccount,
                  toggle: () => flow.chooseWithAccount(!flow.withAccount),
                })
              : [],
          )
        : []
    return isBrowsing && !relativePathNeedsActiveProject
      ? buildBrowseGroups({
          browseEntries: visibleBrowseEntries,
          browseQuery: query,
          canBrowseUp: browsePath.canBrowseUp,
          upIcon: <CornerLeftUp aria-hidden className={ITEM_ICON_CLASS} />,
          directoryIcon: <Folder aria-hidden className={ITEM_ICON_CLASS} />,
          browseUp,
          browseTo,
        })
      : []
  })()

  /* ── keys ── */

  const highlightedItem = findHighlightedCommandPaletteItem(groups, highlighted)
  const useMetaForMod = shortcutPlatform() === 'mac'
  const submitShortcutLabel = highlightedItem
    ? `${useMetaForMod ? '⌘' : 'Ctrl'} Enter`
    : 'Enter'
  const isSources = step === 'sources'

  const executeItem = (item: CommandPaletteActionItem): void => {
    if (item.disabled || flow.isSubmitting) return
    void item.run()
    field.current?.focus()
  }

  function handleKeyDown(event: PaletteKeyEvent): void {
    // Confirming an IME candidate must not submit a path or select a row.
    if (event.nativeEvent.isComposing || event.keyCode === 229) {
      if (event.key === 'Enter') event.preventBaseUIHandler()
      return
    }
    const claim = () => {
      event.preventBaseUIHandler()
      event.preventDefault()
    }
    if (event.key === 'Enter') {
      const isPrimaryModifierPressed = useMetaForMod
        ? event.metaKey && !event.ctrlKey
        : event.ctrlKey && !event.metaKey
      claim()
      // Held down, it would run on through the next pages.
      if (event.repeat) return
      const item =
        highlightedItem ??
        (isSources
          ? (groups
              .flatMap((group) => group.items)
              .find((each) => !each.disabled) ?? null)
          : null)
      if (item && (isSources || !isPrimaryModifierPressed)) executeItem(item)
      else if (!isSources) submit()
      return
    }
    if (event.shiftKey && (event.key === 'Home' || event.key === 'End')) {
      // The list's own keys would cancel these; they extend the text selection.
      event.preventBaseUIHandler()
      return
    }
    if (event.ctrlKey || event.shiftKey || event.altKey || event.metaKey) return

    if (event.key === 'Backspace' && query === '' && !event.repeat) {
      claim()
      popView()
      return
    }
    if (event.key === 'Tab' && isBrowsing && !relativePathNeedsActiveProject) {
      if (highlighted === 'browse:up') {
        claim()
        void browseUp()
        return
      }
      const highlightedEntry = visibleBrowseEntries.find(
        (entry) => `browse:${entry.fullPath}` === highlighted,
      )
      const completion = highlightedEntry
        ? { name: highlightedEntry.name, isComplete: true }
        : getFilesystemBrowseTabCompletion(
            visibleBrowseEntries,
            browsePath.filterQuery,
          )
      if (completion?.isComplete) {
        claim()
        void browseTo(completion.name)
      } else if (completion) {
        claim()
        flow.advance(`${browsePath.directoryPath}${completion.name}`)
      } else if (listing.isPending) {
        // Nothing to complete yet; keep Tab so a fast typist is not thrown out while entries load.
        claim()
      }
    }
  }

  /* ── wording ── */

  const willCreateProjectPath =
    isBrowsing &&
    !relativePathNeedsActiveProject &&
    canBrowse &&
    !listing.isPending &&
    query.trim().length > 0 &&
    !highlightedItem &&
    (hasTrailingPathSeparator(query)
      ? listing.missing
      : exactBrowseEntry === null &&
        (listing.result !== null || listing.missing))
  const submitActionLabel = willCreateProjectPath ? 'Create & Add' : 'Add'
  const isCloning = flow.isRemoteProjectLookingUp || flow.isSubmitting
  const action =
    step === 'new'
      ? {
          label: flow.isSubmitting ? 'Creating' : 'Create',
          name: 'Create',
          disabled: flow.isSubmitting || flow.newProjectName.length === 0,
        }
      : cloneSource
        ? {
            label: isCloning ? 'Cloning' : 'Clone',
            name: 'Clone',
            disabled: isCloning || query.trim().length === 0,
          }
        : isFolderStep
          ? {
              label: flow.isSubmitting ? 'Adding' : submitActionLabel,
              name: submitActionLabel,
              disabled:
                flow.isSubmitting ||
                relativePathNeedsActiveProject ||
                query.trim().length === 0,
            }
          : null
  const submitButtonId = useId()

  const placeholder = isSources
    ? 'Search...'
    : step === 'new'
      ? 'Project name'
      : cloneSource
        ? remoteProjectInputPlaceholder(cloneSource)
        : 'Enter path (e.g. ~/projects/my-app)'
  const emptyStateMessage = cloneSource
    ? cloneSource === 'url'
      ? 'Enter a Git clone URL and press Enter to clone it.'
      : 'Enter a repository path and press Enter to clone it.'
    : relativePathNeedsActiveProject
      ? 'Relative paths require an active project.'
      : isSources
        ? 'No matching commands.'
        : listing.isPending
          ? 'Loading folders...'
          : willCreateProjectPath
            ? 'Press Enter to create this folder and add it as a project.'
            : 'Enter a path, such as ~/projects/my-app.'

  // A folder that isn't there yet is made; any other reason is the person's to know.
  const folderError = !hasBrowseTarget
    ? null
    : canBrowse
      ? listing.missing
        ? null
        : listing.error
      : 'Folders can’t be listed without the IDE worker. A whole path can still be entered.'
  const listNote = byAddress
    ? `${chosen?.hint} It is cloned with this computer’s Git sign-in.`
    : !source?.canList
      ? null
      : list?.isPending
        ? 'Loading your repositories...'
        : list?.error
          ? `Your ${addProjectRemoteSourceLabel(source.worker)} repositories can’t be listed: ${list.error}`
          : null

  return (
    <CommandPaletteContent
      key={pageKey}
      ref={field}
      label={isSources ? 'Add project' : placeholder}
      phone={phone}
      query={query}
      placeholder={placeholder}
      leftToRight={isBrowsing || cloneSource !== null}
      describedBy={action ? submitButtonId : undefined}
      inputAccessory={
        action ? (
          <CommandPaletteSubmitButton
            id={submitButtonId}
            label={action.label}
            shortcutLabel={submitShortcutLabel}
            ariaLabel={`${action.name} (${submitShortcutLabel})`}
            disabled={action.disabled}
            onSubmit={submit}
            phone={phone}
          />
        ) : null
      }
      onQueryChange={(next) =>
        flow.handleQueryChange(
          isFolderStep ? resolvePastedPath(query, next) : next,
        )
      }
      onKeyDown={handleKeyDown}
      onBack={popView}
      groups={groups}
      autoHighlight={isSources}
      highlighted={highlighted}
      onHighlight={flow.setHighlighted}
      pendingItemValue={flow.pendingBrowseItemValue}
      onExecuteItem={executeItem}
      emptyStateMessage={emptyStateMessage}
      footerActionLabel={
        isSources || highlightedItem
          ? highlightedItem?.checked === undefined
            ? 'Select'
            : 'Toggle'
          : action?.name
      }
    >
      {step === 'new' ? (
        <NewProjectSummary
          name={flow.newProjectName}
          pathPreview={getNewProjectPathPreview(
            flow.projectsRoot,
            flow.newProjectName,
          )}
          projectsRoot={flow.projectsRoot}
        />
      ) : null}
      {folderError ? (
        <p role="alert" className="px-4 py-3 text-sm text-muted-foreground">
          {folderError}
        </p>
      ) : null}
      {cloneSource && !flow.existingRepository ? (
        <p role="status" className="px-4 pt-3 text-xs text-muted-foreground">
          {`Goes in ${tildePath(flow.projectsRoot)}.${listNote ? ` ${listNote}` : ''}`}
        </p>
      ) : null}
    </CommandPaletteContent>
  )
}
