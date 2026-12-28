/**
 * The rows of the "Add project" screen.
 *
 * Taken from T3 Code (`buildAddProjectSourceGroups` and what follows it in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: what the sources are is in `sources.ts`. Added: the folder of a new
 * project, the account's repositories, a repository that is here already,
 * cloning with that account and fetching older versions later.
 */
import {
  ChevronRight,
  Folder,
  FolderGit2,
  FolderPlus,
  History,
  KeyRound,
  TriangleAlert,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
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
  projectsRoot: string
  startNewProjectFolder: (pendingItemValue: string) => Promise<void>
  showExistingProjectSources: () => void
}): CommandPaletteGroup[] {
  return [
    {
      value: 'new-project-options',
      label: 'Options',
      items: [
        {
          kind: 'action',
          value: 'new-project:folder',
          searchTerms: [],
          title: 'Folder',
          description: tildePath(input.projectsRoot),
          icon: <Folder aria-hidden className={ITEM_ICON_CLASS} />,
          titleTrailingContent: OPENS,
          run: () => input.startNewProjectFolder('new-project:folder'),
        },
      ],
    },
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

/** iii: what stands above the folders a clone can go to. */
export function buildCloneGroups(input: {
  existing: ExistingRepository | null
  projects: readonly ChatProject[]
  /** The signed-in account it can be cloned with, if there is one. */
  account: { service: string; isUsed: boolean; toggle: () => void } | null
  olderFilesLater: boolean
  toggleOlderFilesLater: () => void
  openRepositoryProject: () => void
  cloneSecondCopy: () => Promise<void>
}): CommandPaletteGroup[] {
  if (input.existing) {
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
            description: 'Another project, in the folder above',
            icon: <FolderGit2 aria-hidden className={ITEM_ICON_CLASS} />,
            run: input.cloneSecondCopy,
          },
        ],
      },
    ]
  }
  const { account } = input
  return [
    {
      value: 'clone-options',
      label: 'Options',
      items: [
        ...(account
          ? [
              optionItem({
                value: 'clone:with-account',
                title: `Use your ${account.service} account`,
                description:
                  'Also for private repositories. Later fetches use this computer’s Git sign-in.',
                icon: <KeyRound aria-hidden className={ITEM_ICON_CLASS} />,
                checked: account.isUsed,
                toggle: account.toggle,
              }),
            ]
          : []),
        // With an account everything is fetched at once.
        ...(account?.isUsed
          ? []
          : [
              optionItem({
                value: 'clone:older-files-later',
                title: 'Older versions only when needed',
                description:
                  'For a very large repository. Fetching them later needs the network.',
                icon: <History aria-hidden className={ITEM_ICON_CLASS} />,
                checked: input.olderFilesLater,
                toggle: input.toggleOlderFilesLater,
              }),
            ]),
      ],
    },
  ]
}

function optionItem(option: {
  value: string
  title: string
  description: string
  icon: ReactNode
  checked: boolean
  toggle: () => void
}): CommandPaletteActionItem {
  const { toggle, ...item } = option
  return {
    ...item,
    kind: 'action',
    searchTerms: [],
    titleTrailingContent: (
      <span className="pointer-events-none ms-auto flex">
        <Checkbox checked={option.checked} tabIndex={-1} aria-hidden />
      </span>
    ),
    run: async () => toggle(),
  }
}
