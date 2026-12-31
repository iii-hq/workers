/**
 * The "Add project" screen: where a project comes from, then which one. This
 * is what happens when one is submitted; the pages are in
 * `use-add-project-views.ts`, their rows in `add-project-groups.tsx`.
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
  normalizePastedCloneUrl,
  projectFolderName,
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
import {
  hostPath,
  loadHostFolders,
  NO_FOLDERS,
  startingFolder,
} from './folder-listing'
import { createNamedProject } from './new-project'
import {
  addProjectRemoteSourceLabel,
  addProjectRemoteSourcePathHint,
  githubIncompleteOwnerRepositoryMessage,
} from './operations'
import {
  findProjectByPath,
  isExplicitRelativeProjectPath,
  isUnsupportedWindowsProjectPath,
} from './paths'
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
    cloneSource,
    existingRepository,
    setExistingRepository,
    cloneLookupGeneration,
    isRemoteProjectLookingUp,
    setIsRemoteProjectLookingUp,
    captureView,
    currentHost,
  } = views
  useEffect(() => pageShows(step, query), [step, query])
  useEffect(() => pageCloses, [])
  const [withAccount, setWithAccount] = useState(loadCloneWithAccount)
  const chooseWithAccount = (yes: boolean): void => {
    setWithAccount(yes)
    saveCloneWithAccount(yes)
  }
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
      await createNamedProject(newProjectName, (project) =>
        open((to) => to.openProject(project, project.folders[0] ?? '')),
      )
    })

  /* ── a clone ── */

  /** The person has closed the page that the repository was cloned from. */
  const offerInCorner = (
    attempt: CloneAttempt,
    { projectId, projectName }: Omit<ExistingRepository, 'attempt'>,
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

  const clone = async (
    attempt: CloneAttempt,
    /** The address had a login, which was taken out. */
    loginRemoved = false,
  ): Promise<void> => {
    const asked = captureView()
    const tell = failureTeller()
    const outcome = await startProjectClone(attempt)
    if (outcome.kind === 'cloning') {
      const { project } = outcome
      if (loginRemoved)
        toastManager.add(
          stackedToast({
            type: 'info',
            title: 'The login in the address is not used',
            description: 'Git’s own sign-in on this computer is.',
          }),
        )
      asked.open((to) => to.openProject(project, project.folders[0] ?? ''))
      return
    }
    if (outcome.kind === 'repository-exists') {
      // It is about this attempt: whatever else is on the screen, it isn't.
      const where = asked.now()
      if (where === 'here') setExistingRepository({ ...outcome, attempt })
      else if (where === 'gone') offerInCorner(attempt, outcome)
      return
    }
    // The next press goes without it, as the message says. Not remembered:
    // the account can be set up any time.
    if (outcome.noAccount) setWithAccount(false)
    tell('Clone failed', outcome.message)
  }

  /** Another project has it: this one goes into a folder of its own. */
  const cloneSecondCopy = (): Promise<void> =>
    submit(async () => {
      if (existingRepository)
        await clone({ ...existingRepository.attempt, second_copy: true })
    })

  /** With the account that is chosen, where it can be used; else without one. */
  const attemptFor = async (
    url: string,
    account: string | null,
  ): Promise<CloneAttempt> => {
    if (account === null || !accountFits(account, url)) return { url }
    // A quick press can come before the page knows where `~` is.
    const known = await loadHostFolders()
    const root = startingFolder(host.projectsFolder, known)
    const wanted = `${root}${projectFolderName(url)}`
    const path = hostPath(wanted, null, known) ?? wanted
    return { url, withAccount: { worker: account, path } }
  }

  /** iii: one out of the list; it needs no looking up. */
  const chooseRepository = (
    { url }: RepositoryInfo,
    /** The worker whose account is used, or none. */
    account: string | null,
  ): Promise<void> => {
    // One that is being looked up is not wanted any more.
    cloneLookupGeneration.current += 1
    setIsRemoteProjectLookingUp(false)
    return submit(async () => clone(await attemptFor(url, account)))
  }

  const submitRepository = async (
    /** Where the service's repositories are, as far as it is known. */
    hosts: readonly string[],
    /** Nobody can be asked about it: what was typed becomes an address. */
    byAddress: boolean,
    /** The worker whose account is used, or none. */
    account: string | null,
  ): Promise<void> => {
    const source = cloneSource
    const rawRepository = query.trim()
    if (source === null || rawRepository.length === 0) return
    if (isRemoteProjectLookingUp) return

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
    const cloneFrom = (remoteUrl: string): Promise<void> =>
      submit(async () =>
        clone(await attemptFor(remoteUrl, account), loginRemoved),
      )
    if (source === 'url') {
      await cloneFrom(normalizePastedCloneUrl(url))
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
      else await cloneFrom(remoteUrl)
      return
    }

    setIsRemoteProjectLookingUp(true)
    const tell = failureTeller()
    const lookupGeneration = ++cloneLookupGeneration.current
    try {
      const repository = await viewRepository(source, name)
      if (lookupGeneration !== cloneLookupGeneration.current) return
      setIsRemoteProjectLookingUp(false)
      await cloneFrom(repository.url)
    } catch (error) {
      if (lookupGeneration !== cloneLookupGeneration.current) return
      setIsRemoteProjectLookingUp(false)
      tell('Repository lookup failed', projectErrorMessage(error))
    }
  }

  const openRepositoryProject = (): void => {
    const project = host.projects.find(
      ({ id }) => id === existingRepository?.projectId,
    )
    if (project) captureView().open((to) => to.openExistingProject(project))
  }

  return {
    ...views,
    withAccount,
    chooseWithAccount,
    newProjectName,
    isSubmitting,
    chooseRepository,
    submitBrowseFolder,
    submitNewProject,
    submitRepository,
    cloneSecondCopy,
    openRepositoryProject,
  }
}

export type AddProject = ReturnType<typeof useAddProject>
