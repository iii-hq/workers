/**
 * What the "Add project" screen works with: its steps, where a clone goes, and
 * which services it offers.
 *
 * Taken from T3 Code (packages/client-runtime/src/operations/projects.ts and
 * contractLabels.ts at 5a09406d4c, https://github.com/pingdotgg/t3code),
 * changed for iii. Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: a service is a worker that can look up a repository
 * (`<worker>::repo::view`), and there is one engine, so no environments.
 */
import type {
  RepositoryInfo,
  RepositorySource,
} from '@/lib/backend/repositories'
import {
  appendBrowsePathSegment,
  ensureBrowseDirectoryPath,
  isExplicitRelativePath,
  isHostPath,
  newProjectFolderName,
} from './paths'

/** `url`, or the name of a service's worker. */
export type AddProjectRemoteSource = string

export interface AddProjectRemoteSourceReadinessEntry {
  readonly ready: boolean
  readonly hint: string | null
}

export type AddProjectCloneFlow =
  | {
      readonly step: 'repository'
      readonly source: AddProjectRemoteSource
    }
  | {
      readonly step: 'confirm'
      readonly source: AddProjectRemoteSource
      readonly repositoryInput: string
      readonly repository: RepositoryInfo | null
      readonly remoteUrl: string
      /** iii: the address had a login, which was taken out. */
      readonly loginRemoved: boolean
    }

const SOURCE_CONTROL_CLIENTS: Record<
  string,
  { pickerLabel: string; repositoryPathHint: string }
> = {
  github: { pickerLabel: 'GitHub', repositoryPathHint: 'owner/repo' },
  gitlab: { pickerLabel: 'GitLab', repositoryPathHint: 'group/project' },
  bitbucket: {
    pickerLabel: 'Bitbucket',
    repositoryPathHint: 'workspace/repository',
  },
  forgejo: { pickerLabel: 'Forgejo / Gitea', repositoryPathHint: 'owner/repo' },
  'azure-devops': {
    pickerLabel: 'Azure DevOps',
    repositoryPathHint: 'project/repository',
  },
}

export function addProjectRemoteSourceLabel(
  source: AddProjectRemoteSource,
): string {
  if (source === 'url') return 'Git URL'
  if (Object.hasOwn(SOURCE_CONTROL_CLIENTS, source))
    return SOURCE_CONTROL_CLIENTS[source].pickerLabel
  const words = source.replace(/[-_]+/g, ' ').trim()
  return words.charAt(0).toUpperCase() + words.slice(1)
}

export function addProjectRemoteSourcePathHint(
  source: AddProjectRemoteSource,
): string {
  if (source === 'url') return 'URL'
  return Object.hasOwn(SOURCE_CONTROL_CLIENTS, source)
    ? SOURCE_CONTROL_CLIENTS[source].repositoryPathHint
    : 'owner/repo'
}

/** Owner present, repository name missing: `owner/` or `owner//`. */
const INCOMPLETE_GITHUB_OWNER_PATH = /^[A-Za-z0-9](?:[A-Za-z0-9_-]{0,38})\/+$/

/**
 * Message to show when a GitHub add-project field is only `owner/`.
 * Lookup would send that to GitHub and come back as a generic failure.
 */
export function githubIncompleteOwnerRepositoryMessage(
  source: AddProjectRemoteSource,
  input: string,
): string | null {
  if (source !== 'github') return null
  if (!INCOMPLETE_GITHUB_OWNER_PATH.test(input.trim())) return null
  return 'Enter the full owner/repository name.'
}

/** Those that are ready first, then by name. */
export function sortAddProjectProviderSources(
  sources: readonly RepositorySource[],
  readiness: (source: AddProjectRemoteSource) => {
    readonly ready: boolean
  },
): readonly RepositorySource[] {
  return [...sources].sort(
    (left, right) =>
      Number(readiness(right.worker).ready) -
        Number(readiness(left.worker).ready) ||
      addProjectRemoteSourceLabel(left.worker).localeCompare(
        addProjectRemoteSourceLabel(right.worker),
      ),
  )
}

export function getAddProjectInitialQuery(
  baseDirectory: string | null | undefined,
): string {
  const trimmed = baseDirectory?.trim() ?? ''
  if (trimmed.length === 0) return '~/'
  // A bare relative setting such as `Desktop/dev` means a folder under home. The browser
  // navigates `~/` but not `~\` home paths.
  const isAnchored =
    trimmed === '~' || isHostPath(trimmed) || isExplicitRelativePath(trimmed)
  return ensureBrowseDirectoryPath(isAnchored ? trimmed : `~/${trimmed}`)
}

export function getCloneDestinationPath(
  directoryPath: string,
  directoryName: string | null | undefined,
): string {
  const name = directoryName?.trim() ?? ''
  if (name.length === 0) return directoryPath
  return `${ensureBrowseDirectoryPath(directoryPath)}${name}`
}

export function getNewProjectPathPreview(
  newProjectsRoot: string,
  name: string,
): string {
  return getCloneDestinationPath(newProjectsRoot, newProjectFolderName(name))
}

export function getCloneDestinationBrowsePath(input: {
  readonly browseDirectoryPath: string
  readonly selectedDirectoryName: string
  readonly cloneDirectoryName: string
}): string {
  const selectedDirectoryPath = appendBrowsePathSegment(
    input.browseDirectoryPath,
    input.selectedDirectoryName,
  )
  return input.selectedDirectoryName === input.cloneDirectoryName
    ? selectedDirectoryPath
    : getCloneDestinationPath(selectedDirectoryPath, input.cloneDirectoryName)
}
