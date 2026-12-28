/**
 * The rows of the "Add project" screen.
 *
 * Taken from T3 Code (`buildAddProjectSourceGroups` and what follows it in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: a service has a row when there is a worker for it. Added: the folder of a
 * new project, the account's repositories, a repository that is here already and
 * fetching older versions later.
 */
import {
  ChevronRight,
  Folder,
  FolderGit2,
  FolderPlus,
  History,
  TriangleAlert,
} from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import type {
  RepositoryInfo,
  RepositorySource,
} from '@/lib/backend/repositories'
import type { ChatCapabilities } from '@/lib/chat-capabilities'
import { remoteProjectSourceIcon } from './CommandPaletteAddProject'
import {
  type AddProjectRemoteSource,
  type AddProjectRemoteSourceReadinessEntry,
  addProjectRemoteSourceLabel,
  addProjectRemoteSourcePathHint,
  sortAddProjectProviderSources,
} from './operations'
import {
  type CommandPaletteActionItem,
  type CommandPaletteGroup,
  ITEM_ICON_CLASS,
} from './palette-logic'
import type { ExistingRepository } from './use-add-project-views'
import type { RepositoryList } from './use-repository-lists'

/** The worker that does what touches the disk. */
const IDE_WORKER = 'ide'
const IDE_HINT = 'Needs the IDE worker, or a newer one.'
const READY: AddProjectRemoteSourceReadinessEntry = { ready: true, hint: null }
const OPENS = (
  <ChevronRight
    aria-hidden
    className="ms-auto size-4 shrink-0 text-ink-ghost"
  />
)

function setupRequired(label: string, hint: string, onOpen: () => void) {
  return (
    <Button
      variant="outline"
      size="sm"
      className="ms-auto shrink-0"
      aria-label={`Setup Required: ${label}`}
      title={hint}
      onClick={onOpen}
    >
      <TriangleAlert aria-hidden className="text-warn" />
      Setup Required
    </Button>
  )
}

export function buildAddProjectSourceGroups(input: {
  capabilities: ChatCapabilities
  lists: Readonly<Record<string, RepositoryList>>
  openWorkerSetup: (worker: string) => void
  startNewProject: () => void
  startAddProjectBrowse: (pendingItemValue: string) => Promise<void>
  startAddProjectClone: (source: AddProjectRemoteSource) => void
}): CommandPaletteGroup[] {
  const { capabilities: caps, openWorkerSetup } = input
  const row = (
    item: Omit<CommandPaletteActionItem, 'kind'>,
    readiness: AddProjectRemoteSourceReadinessEntry,
    worker: string,
  ): CommandPaletteActionItem =>
    readiness.ready
      ? { kind: 'action', ...item }
      : {
          kind: 'action',
          ...item,
          searchTerms: [...item.searchTerms, 'setup required'],
          // A row that can't be taken says why.
          description: readiness.hint ?? item.description,
          disabled: true,
          titleTrailingContent: setupRequired(
            item.title,
            readiness.hint ?? '',
            () => openWorkerSetup(worker),
          ),
          run: async () => {},
        }

  const localFolderItemValue = 'action:add-project:local'
  const sourceItems: CommandPaletteActionItem[] = []

  if (caps.createNewProjects) {
    sourceItems.push(
      row(
        {
          value: 'action:add-project:new',
          searchTerms: [
            'new project',
            'create',
            'empty',
            'repository',
            'git init',
          ],
          title: 'New project',
          description: 'Start a new Git repository from a name',
          icon: <FolderGit2 aria-hidden className={ITEM_ICON_CLASS} />,
          run: async () => input.startNewProject(),
        },
        caps.createRepositories ? READY : { ready: false, hint: IDE_HINT },
        IDE_WORKER,
      ),
    )
  }
  sourceItems.push({
    kind: 'action',
    value: localFolderItemValue,
    searchTerms: ['local', 'folder', 'directory', 'browse'],
    title: 'Local folder',
    description: 'Browse a folder on disk',
    icon: <FolderPlus aria-hidden className={ITEM_ICON_CLASS} />,
    run: () => input.startAddProjectBrowse(localFolderItemValue),
  })

  if (caps.cloneProjects) {
    const readinessOf = (source: AddProjectRemoteSource) => {
      if (!caps.cloneRepositories) return { ready: false, hint: IDE_HINT }
      return input.lists[source]?.signIn
        ? {
            ready: false,
            hint: `${addProjectRemoteSourceLabel(source)} is not authenticated.`,
          }
        : READY
    }
    const orderedSources: AddProjectRemoteSource[] = [
      'url',
      ...sortAddProjectProviderSources(caps.repositorySources, readinessOf).map(
        (source) => source.worker,
      ),
    ]
    for (const source of orderedSources) {
      const label = addProjectRemoteSourceLabel(source)
      sourceItems.push(
        row(
          {
            value: `action:add-project:${source}`,
            searchTerms: [
              'clone',
              'remote',
              'repository',
              'repo',
              'git',
              label,
            ],
            title: source === 'url' ? 'Git URL' : `${label} repository`,
            description:
              source === 'url'
                ? 'Clone from a remote URL'
                : `Clone ${label} ${addProjectRemoteSourcePathHint(source)}`,
            icon: remoteProjectSourceIcon(source, ITEM_ICON_CLASS),
            run: async () => input.startAddProjectClone(source),
          },
          readinessOf(source),
          caps.cloneRepositories ? source : IDE_WORKER,
        ),
      )
    }
  }

  return [{ value: 'sources', label: 'Sources', items: sourceItems }]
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
  return [
    {
      value: 'clone-options',
      label: 'Options',
      items: [
        {
          kind: 'action',
          value: 'clone:older-files-later',
          searchTerms: [],
          title: 'Older versions only when needed',
          description:
            'For a very large repository. Fetching them later needs the network.',
          icon: <History aria-hidden className={ITEM_ICON_CLASS} />,
          titleTrailingContent: (
            <span className="pointer-events-none ms-auto flex">
              <Checkbox
                checked={input.olderFilesLater}
                tabIndex={-1}
                aria-hidden
              />
            </span>
          ),
          checked: input.olderFilesLater,
          run: async () => input.toggleOlderFilesLater(),
        },
      ],
    },
  ]
}
