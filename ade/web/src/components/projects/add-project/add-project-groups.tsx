/**
 * The rows of the "Add project" screen.
 *
 * Taken from T3 Code (`buildAddProjectSourceGroups` and what follows it in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: what the sources are is in `sources.ts`. Added: the account's
 * repositories, cloning with that account, and a repository that is here
 * already.
 */
import {
  ChevronRight,
  Folder,
  FolderGit2,
  FolderPlus,
  KeyRound,
  TriangleAlert,
} from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import type {
  RepositoryInfo,
  RepositorySource,
} from '@/lib/backend/repositories'
import { remoteProjectSourceIcon } from './CommandPaletteAddProject'
import {
  type AddProjectRemoteSource,
  addProjectRemoteSourceLabel,
} from './operations'
import {
  type CommandPaletteActionItem,
  type CommandPaletteGroup,
  ITEM_ICON_CLASS,
} from './palette-logic'
import type { ProjectSource } from './sources'
import type { ExistingRepository } from './use-add-project-views'
import type { RepositoryList } from './use-repository-lists'

const OPENS = (
  <ChevronRight
    aria-hidden
    className="ms-auto size-4 shrink-0 text-ink-ghost"
  />
)

function connectButton(source: ProjectSource, onOpen: () => void) {
  const label = source.ready ? 'Connect' : 'Setup Required'
  return (
    <Button
      variant="outline"
      size="sm"
      className="ms-auto shrink-0"
      aria-label={`${label}: ${source.title}`}
      title={source.hint ?? undefined}
      onClick={onOpen}
      // The list takes every Enter in it for the row that is lit.
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.stopPropagation()
      }}
    >
      {source.ready ? null : (
        <TriangleAlert aria-hidden className="text-warn" />
      )}
      {label}
    </Button>
  )
}

function sourceIcon(id: string) {
  if (id === 'new')
    return <FolderGit2 aria-hidden className={ITEM_ICON_CLASS} />
  if (id === 'local')
    return <FolderPlus aria-hidden className={ITEM_ICON_CLASS} />
  return remoteProjectSourceIcon(id, ITEM_ICON_CLASS)
}

/** One row for each source of `listProjectSources`. */
export function buildAddProjectSourceGroups(input: {
  sources: readonly ProjectSource[]
  openWorkerSetup: (worker: string) => void
  startNewProject: () => void
  startAddProjectBrowse: (pendingItemValue: string) => Promise<void>
  startAddProjectClone: (source: AddProjectRemoteSource) => void
}): CommandPaletteGroup[] {
  const items = input.sources.map((source): CommandPaletteActionItem => {
    const { id, connect } = source
    const value = `action:add-project:${id}`
    return {
      kind: 'action',
      value,
      searchTerms: [
        ...source.searchTerms,
        ...(source.ready ? [] : ['setup required']),
        ...(connect === null ? [] : ['connect']),
      ],
      title: source.title,
      description: source.description,
      icon: sourceIcon(id),
      disabled: !source.ready,
      action:
        connect === null
          ? undefined
          : connectButton(source, () => input.openWorkerSetup(connect)),
      run: async () => {
        if (id === 'new') input.startNewProject()
        else if (id === 'local') await input.startAddProjectBrowse(value)
        else input.startAddProjectClone(id)
      },
    }
  })
  return [{ value: 'sources', label: 'Sources', items }]
}

export function buildNewProjectGroups(input: {
  showExistingProjectSources: () => void
}): CommandPaletteGroup[] {
  return [
    {
      value: 'new-project-existing',
      label: '',
      items: [
        {
          kind: 'action',
          value: 'new-project:existing',
          searchTerms: [],
          title: 'Add existing project',
          description: 'Open a folder or clone a repository',
          icon: <FolderPlus aria-hidden className={ITEM_ICON_CLASS} />,
          titleTrailingContent: OPENS,
          run: async () => input.showExistingProjectSources(),
        },
      ],
    },
  ]
}

/** iii: the account's repositories under the field, then what the service finds. */
export function buildRepositoryGroups(input: {
  source: RepositorySource
  list: RepositoryList | undefined
  found: readonly RepositoryInfo[]
  query: string
  chooseRepository: (repository: RepositoryInfo) => void
}): CommandPaletteGroup[] {
  const label = addProjectRemoteSourceLabel(input.source.worker)
  const words = input.query.toLowerCase().split(/\s+/).filter(Boolean)
  const own = (input.list?.repositories ?? []).filter((repository) => {
    const text =
      `${repository.nameWithOwner} ${repository.description ?? ''}`.toLowerCase()
    return words.every((word) => text.includes(word))
  })
  const shown = new Set(own.map((repository) => repository.nameWithOwner))
  const others = input.found.filter(
    (repository) => !shown.has(repository.nameWithOwner),
  )
  const items = (repositories: readonly RepositoryInfo[]) =>
    repositories.map(
      (repository): CommandPaletteActionItem => ({
        kind: 'action',
        value: `repository:${repository.nameWithOwner}`,
        searchTerms: [],
        title: repository.nameWithOwner,
        description: repository.description,
        icon: remoteProjectSourceIcon(input.source.worker, ITEM_ICON_CLASS),
        run: async () => input.chooseRepository(repository),
      }),
    )
  return [
    { value: 'repositories', label: 'Your repositories', items: items(own) },
    { value: 'found', label: `On ${label}`, items: items(others) },
  ].filter((group) => group.items.length > 0)
}

/** iii: what to do about a repository that another project here has. */
export function buildExistingGroups(input: {
  existing: ExistingRepository
  projects: readonly ChatProject[]
  openRepositoryProject: () => void
  cloneSecondCopy: () => Promise<void>
}): CommandPaletteGroup[] {
  const { projectId, projectName } = input.existing
  const project = input.projects.find(({ id }) => id === projectId)
  const folder = project?.folders[0]
  return [
    {
      value: 'clone-existing',
      label: `“${projectName}” has this repository already`,
      items: [
        {
          kind: 'action',
          value: 'clone:open-existing',
          searchTerms: [],
          title: `Open ${projectName}`,
          description: folder ? tildePath(folder) : undefined,
          icon: <Folder aria-hidden className={ITEM_ICON_CLASS} />,
          run: async () => input.openRepositoryProject(),
        },
        {
          kind: 'action',
          value: 'clone:second-copy',
          searchTerms: [],
          title: 'Clone a second copy',
          description: 'Another project, in a folder of its own',
          icon: <FolderGit2 aria-hidden className={ITEM_ICON_CLASS} />,
          run: input.cloneSecondCopy,
        },
      ],
    },
  ]
}

/** iii: with whose sign-in a repository of the service is cloned. */
export function buildAccountGroups(account: {
  readonly service: string
  readonly isUsed: boolean
  readonly toggle: () => void
}): CommandPaletteGroup[] {
  return [
    {
      value: 'clone-options',
      label: 'Options',
      items: [
        {
          kind: 'action',
          value: 'clone:with-account',
          searchTerms: [],
          title: `Use your ${account.service} account`,
          description:
            'Also for private repositories. Later fetches use this computer’s Git sign-in.',
          icon: <KeyRound aria-hidden className={ITEM_ICON_CLASS} />,
          titleTrailingContent: (
            <span className="pointer-events-none ms-auto flex">
              <Checkbox checked={account.isUsed} tabIndex={-1} aria-hidden />
            </span>
          ),
          checked: account.isUsed,
          run: async () => account.toggle(),
        },
      ],
    },
  ]
}
