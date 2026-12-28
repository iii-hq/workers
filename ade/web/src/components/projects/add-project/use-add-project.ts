/**
 * The "Add project" screen: where a project comes from, then the repository,
 * then its folder. This is what happens when one is submitted; the pages are
 * in `use-add-project-views.ts`, their rows in `add-project-groups.tsx`.
 *
 * Taken from T3 Code (`OpenCommandPaletteDialog` in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: the harness makes the project, its answer can be another project that is
 * there already, and nothing is published to a host.
 */
import { useEffect, useRef, useState } from 'react'
import { stackedToast, toastManager } from '@/components/ui/Toast'
import {
  accountFits,
  loadCloneWithAccount,
  saveCloneWithAccount,
} from '@/lib/backend/account-clones'
import { projectErrorMessage } from '@/lib/backend/project-clones'
import { tildePath } from '@/lib/backend/projects'
import { type RepositoryInfo, viewRepository } from '@/lib/backend/repositories'
import { addFolderProject, readyFolder } from './add-folder-project'
import { type CloneAttempt, startProjectClone } from './clone-project'
import {
  getCloneDirectoryName,
  normalizePastedCloneUrl,
  repositoryAddress,
  repositoryNameIn,
  withoutPastedLogin,
} from './clone-url'
import {
  failureTeller,
  pageCloses,
  pageShows,
  reportFailure,
} from './failure-message'
import { hostPath, NO_FOLDERS } from './folder-listing'
import { createNamedProject } from './new-project'
import {
  type AddProjectRemoteSource,
  addProjectRemoteSourceLabel,
  addProjectRemoteSourcePathHint,
  getAddProjectInitialQuery,
  getCloneDestinationPath,
  githubIncompleteOwnerRepositoryMessage,
} from './operations'
import {
  findProjectByPath,
  isExplicitRelativeProjectPath,
  isUnsupportedWindowsProjectPath,
} from './paths'
import { rememberTyped, typedBefore } from './typed-text'
import {
  type AddProjectHost,
  type ExistingRepository,
  useAddProjectViews,
} from './use-add-project-views'

export function useAddProject(
  host: AddProjectHost,
  /** The source it begins at; `null` for the list of them. */
  start: string | null,
) {
  const views = useAddProjectViews(host, start)
  const {
    query,
    step,
    folders,
    leaveView,
    popView,
    showDestination,
    addProjectCloneFlow,
    setAddProjectCloneFlow,
    existingRepository,
    setExistingRepository,
    projectsRoot,
    chooseProjectsRoot,
    cloneLookupGeneration,
    isRemoteProjectLookingUp,
    setIsRemoteProjectLookingUp,
    captureView,
    currentHost,
  } = views
  useEffect(() => pageShows(step, query), [step, query])
  useEffect(() => pageCloses, [])
  const [olderFilesLater, setOlderFilesLater] = useState(false)
  const [withAccount, setWithAccount] = useState(loadCloneWithAccount)
  const chooseWithAccount = (yes: boolean): void => {
    setWithAccount(yes)
    saveCloneWithAccount(yes)
  }
  /** The worker whose account the repository on the page can be cloned with. */
  const cloneAccount =
    addProjectCloneFlow?.step === 'confirm' &&
    host.capabilities.cloneWithAccount &&
    host.capabilities.repositorySources.some(
      ({ worker }) => worker === addProjectCloneFlow.source,
    ) &&
    accountFits(addProjectCloneFlow.source, addProjectCloneFlow.remoteUrl)
      ? addProjectCloneFlow.source
      : null
  // State lags a render behind, so a repeated Enter could start a second one.
  const submitting = useRef(false)
  const [isSubmitting, setIsSubmitting] = useState(false)

  /* ── a project ── */

  /** One at a time, whatever is pressed. */
  const submit = async (run: () => Promise<void>): Promise<void> => {
    if (submitting.current) return
    submitting.current = true
    setIsSubmitting(true)
    try {
      await run()
    } finally {
      submitting.current = false
      setIsSubmitting(false)
    }
  }

  /** The whole path of what was typed, or why it can't be one. */
  const resolveTypedPath = (raw: string, title: string): string | null => {
    const known = folders ?? NO_FOLDERS
    const typed = raw.trim()
    if (typed.length === 0) return null
    if (isUnsupportedWindowsProjectPath(typed, known.platform)) {
      reportFailure(title, 'Windows-style paths are only supported on Windows.')
      return null
    }
    if (isExplicitRelativeProjectPath(typed) && !host.currentProjectCwd) {
      reportFailure(title, 'Relative paths require an active project.')
      return null
    }
    // Without a known home folder the harness writes `~` out itself.
    return hostPath(typed, host.currentProjectCwd, known) ?? typed
  }

  const submitBrowseFolder = (rawCwd: string): Promise<void> =>
    submit(async () => {
      const cwd = resolveTypedPath(rawCwd, 'Failed to add project')
      if (cwd === null) return
      if (step === 'folder') {
        chooseProjectsRoot(cwd)
        popView()
        return
      }
      const { open } = captureView()
      const tell = failureTeller()
      const existing = findProjectByPath(host.projects, cwd)
      if (existing) {
        open((to) => to.openExistingProject(existing))
        return
      }
      try {
        if (!host.capabilities.projects) {
          const folder = await readyFolder(cwd)
          open((to) => {
            to.openFolder(folder).catch((error: unknown) =>
              tell('Failed to add project', projectErrorMessage(error)),
            )
          })
          return
        }
        const added = await addFolderProject(cwd, host.canBrowse)
        const opened = open((to) =>
          added.kind === 'existing'
            ? to.openExistingProject(added.project)
            : to.openProject(added.project, added.folder),
        )
        // One that opens needs no word, unless chats came along.
        if (added.kind === 'created' && (!opened || added.moved > 0))
          toastManager.add(
            stackedToast({
              type: 'success',
              title: `Added ${added.project.name}`,
              description:
                added.moved === 0
                  ? tildePath(added.folder)
                  : added.moved === 1
                    ? 'The chat in this folder is in it now.'
                    : `The ${added.moved} chats in this folder are in it now.`,
            }),
          )
      } catch (error) {
        tell('Failed to add project', projectErrorMessage(error))
      }
    })

  const newProjectName = query.trim()
  const submitNewProject = (): Promise<void> =>
    submit(async () => {
      if (step !== 'new' || newProjectName.length === 0) return
      const { open } = captureView()
      const folder = resolveTypedPath(
        projectsRoot,
        'Could not create the project',
      )
      if (folder === null) return
      await createNamedProject({ name: newProjectName, folder }, (project) =>
        open((to) => to.openProject(project, project.folders[0] ?? '')),
      )
    })

  /* ── a clone ── */

  const confirmRepository = (
    source: AddProjectRemoteSource,
    repositoryInput: string,
    repository: RepositoryInfo | null,
    remoteUrl: string,
    loginRemoved: boolean,
  ): void => {
    leaveView()
    const typed = typedBefore(`to:${remoteUrl}`)
    rememberTyped(`clone:${source}`, repositoryInput)
    setOlderFilesLater(false)
    setAddProjectCloneFlow({
      step: 'confirm',
      source,
      repositoryInput,
      repository,
      remoteUrl,
      loginRemoved,
    })
    showDestination(
      typed ??
        getCloneDestinationPath(
          getAddProjectInitialQuery(host.projectsFolder),
          getCloneDirectoryName(repository?.nameWithOwner ?? remoteUrl),
        ),
    )
  }

  /** iii: one out of the list; it needs no looking up. */
  const chooseRepository = (repository: RepositoryInfo): void => {
    if (!addProjectCloneFlow) return
    confirmRepository(
      addProjectCloneFlow.source,
      repository.nameWithOwner,
      repository,
      repository.url,
      false,
    )
  }

  const submitRepository = async (
    /** Where the service's repositories are, as far as it is known. */
    hosts: readonly string[],
    /** Nobody can be asked about it: what was typed becomes an address. */
    byAddress: boolean,
  ): Promise<void> => {
    if (addProjectCloneFlow?.step !== 'repository') return
    const { source } = addProjectCloneFlow
    const rawRepository = query.trim()
    if (rawRepository.length === 0 || isRemoteProjectLookingUp) return

    const incompleteOwnerMessage = githubIncompleteOwnerRepositoryMessage(
      source,
      rawRepository,
    )
    if (incompleteOwnerMessage) {
      reportFailure('Repository name incomplete', incompleteOwnerMessage)
      return
    }
    const cleaned = withoutPastedLogin(rawRepository)
    if (cleaned === null) {
      reportFailure(
        'Clone failed',
        'There is an “@” in this address where only a login has one. Paste it without the login.',
      )
      return
    }
    const { url, loginRemoved } = cleaned
    const repositoryInput = loginRemoved ? url : rawRepository
    if (source === 'url') {
      const remoteUrl = normalizePastedCloneUrl(url)
      confirmRepository(source, repositoryInput, null, remoteUrl, loginRemoved)
      return
    }
    const name = repositoryNameIn(source, url, hosts)
    if (name === null) {
      const label = addProjectRemoteSourceLabel(source)
      reportFailure(
        'Repository lookup failed',
        `This is not the address of a ${label} repository. Clone it with Git URL.`,
      )
      return
    }
    if (byAddress) {
      const remoteUrl = repositoryAddress(source, url)
      if (remoteUrl === null)
        reportFailure(
          'Repository name incomplete',
          `Enter it as ${addProjectRemoteSourcePathHint(source)}, or enter its whole address.`,
        )
      else
        confirmRepository(
          source,
          repositoryInput,
          null,
          remoteUrl,
          loginRemoved,
        )
      return
    }

    setIsRemoteProjectLookingUp(true)
    const tell = failureTeller()
    const lookupGeneration = ++cloneLookupGeneration.current
    try {
      const repository = await viewRepository(source, name)
      if (lookupGeneration !== cloneLookupGeneration.current) return
      setIsRemoteProjectLookingUp(false)
      confirmRepository(
        source,
        repositoryInput,
        repository,
        repository.url,
        loginRemoved,
      )
    } catch (error) {
      if (lookupGeneration !== cloneLookupGeneration.current) return
      setIsRemoteProjectLookingUp(false)
      tell('Repository lookup failed', projectErrorMessage(error))
    }
  }

  /** The person has closed the page that the repository was cloned from. */
  const offerInCorner = (
    attempt: CloneAttempt,
    { projectId, projectName }: ExistingRepository,
  ): void => {
    const id = toastManager.add(
      stackedToast({
        type: 'info',
        title: `“${projectName}” has this repository already`,
        timeout: 0,
        actionProps: {
          children: `Open ${projectName}`,
          onClick: () => {
            toastManager.close(id)
            const to = currentHost()
            const project = to.projects.find((each) => each.id === projectId)
            if (project) to.openExistingProject(project)
          },
        },
        data: {
          secondaryActionProps: {
            children: 'Clone a second copy',
            onClick: () => {
              toastManager.close(id)
              void clone({ ...attempt, second_copy: true })
            },
          },
        },
      }),
    )
  }

  const clone = async (attempt: CloneAttempt): Promise<void> => {
    const asked = captureView()
    const tell = failureTeller()
    const outcome = await startProjectClone(attempt)
    if (outcome.kind === 'cloning') {
      const { project } = outcome
      asked.open((to) =>
        to.openProject(project, project.folders[0] ?? attempt.path),
      )
      return
    }
    if (outcome.kind === 'repository-exists') {
      // It is about this attempt: whatever else is on the screen, it isn't.
      const where = asked.now()
      if (where === 'here') setExistingRepository(outcome)
      else if (where === 'gone') offerInCorner(attempt, outcome)
      return
    }
    // The next press goes without it, as the message says. Not remembered:
    // the account can be set up any time.
    if (outcome.kind === 'refused' && outcome.noAccount) setWithAccount(false)
    const holder =
      outcome.kind === 'folder-taken'
        ? currentHost().projects.find(({ id }) => id === outcome.projectId)
        : undefined
    if (holder) asked.open((to) => to.openExistingProject(holder))
    else tell('Clone failed', outcome.message)
  }

  const submitClone = (
    destinationPathInput: string,
    /** The account that is chosen, or none. */
    account: string | null,
    secondCopy = false,
  ): Promise<void> =>
    submit(async () => {
      if (addProjectCloneFlow?.step !== 'confirm') return
      const path = resolveTypedPath(destinationPathInput, 'Clone failed')
      if (path === null) return
      await clone({
        url: addProjectCloneFlow.remoteUrl,
        path,
        ...(account
          ? { account }
          : olderFilesLater
            ? { older_files_later: true }
            : {}),
        ...(secondCopy ? { second_copy: true } : {}),
      })
    })

  const openRepositoryProject = (): void => {
    const project = host.projects.find(
      ({ id }) => id === existingRepository?.projectId,
    )
    if (project) captureView().open((to) => to.openExistingProject(project))
  }

  return {
    ...views,
    olderFilesLater,
    setOlderFilesLater,
    cloneAccount,
    withAccount,
    chooseWithAccount,
    newProjectName,
    isSubmitting,
    chooseRepository,
    submitBrowseFolder,
    submitNewProject,
    submitRepository,
    submitClone,
    openRepositoryProject,
  }
}

export type AddProject = ReturnType<typeof useAddProject>
