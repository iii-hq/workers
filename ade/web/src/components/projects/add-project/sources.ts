/**
 * Where a project can come from: every source, always in the same order, with
 * what it says, whether it can be chosen, and the worker "Connect" leads to.
 * No React and no engine in here, so the "Add project" screen and the
 * palette's search can show the same list.
 *
 * Taken from T3 Code (`buildAddProjectSourceGroups` in
 * apps/web/src/components/CommandPalette.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: a service works without its worker too, by the repository's address.
 */
import type { ChatCapabilities } from '@/lib/chat-capabilities'
import { publicHostOf } from './clone-url'
import {
  type AddProjectRemoteSource,
  addProjectRemoteSourceLabel,
  addProjectRemoteSourcePathHint,
  sortAddProjectProviderSources,
} from './operations'
import type { RepositoryList } from './use-repository-lists'

/** Listed whether or not there is a worker for them. */
const ALWAYS_LISTED: readonly AddProjectRemoteSource[] = ['github', 'gitlab']

/** What a source needs before it can be chosen, and the worker that has it. */
interface Need {
  readonly hint: string
  readonly worker: string
}
const NEWER_HARNESS: Need = {
  hint: 'Needs a newer harness.',
  worker: 'harness',
}
const NEWER_IDE: Need = {
  hint: 'Needs the IDE worker, or a newer one.',
  worker: 'ide',
}

export interface ProjectSource {
  /** `new`, `local`, `url`, or the name of a service's worker. */
  readonly id: string
  readonly title: string
  /** Of a source that can't be chosen: why. */
  readonly description: string
  readonly searchTerms: readonly string[]
  /** It can be chosen. */
  readonly ready: boolean
  /** Why there is something to connect, or why it can't be chosen. */
  readonly hint: string | null
  /** The worker to open for that (`AddProjectHost.openWorkerSetup`). `null`:
   *  there is nothing to do or nowhere to do it, so no button. */
  readonly connect: string | null
  /** A service nobody can be asked about: what is typed becomes an address,
   *  cloned with the computer's own Git sign-in. */
  readonly byAddress: boolean
}

export interface ProjectSourcesInput {
  readonly capabilities: ChatCapabilities
  /** By worker, as far as they were read. */
  readonly lists?: Readonly<Record<string, RepositoryList>>
  /** The workers that aren't here and can be added. */
  readonly installable?: ReadonlySet<string>
}

/** The services that are listed without a worker. */
export function servicesWithoutWorker(
  capabilities: ChatCapabilities,
): readonly string[] {
  if (!capabilities.loaded) return []
  const here = capabilities.repositorySources.map(({ worker }) => worker)
  return ALWAYS_LISTED.filter((service) => !here.includes(service))
}

type Text = Pick<ProjectSource, 'id' | 'title' | 'description' | 'searchTerms'>

/** A source that needs only the harness and the IDE worker. */
function sourceWith(
  text: Text,
  loaded: boolean,
  need: Need | null,
): ProjectSource {
  // Until the engine's functions are known, nobody can say what is missing.
  const known = loaded ? need : null
  return {
    ...text,
    description: known?.hint ?? text.description,
    ready: loaded && need === null,
    hint: known?.hint ?? null,
    connect: known?.worker ?? null,
    byAddress: false,
  }
}

function serviceSource(
  service: string,
  { capabilities, lists, installable }: ProjectSourcesInput,
  need: Need | null,
): ProjectSource {
  const label = addProjectRemoteSourceLabel(service)
  const path = addProjectRemoteSourcePathHint(service)
  const usual = sourceWith(
    {
      id: service,
      title: `${label} repository`,
      description: `Clone ${label} ${path}`,
      searchTerms: ['clone', 'remote', 'repository', 'repo', 'git', label],
    },
    capabilities.loaded,
    need,
  )
  if (!usual.ready) return usual
  const running = capabilities.repositorySources.some(
    ({ worker }) => worker === service,
  )
  if (running && !lists?.[service]?.signIn) return usual

  const hint = running
    ? `Nobody is signed in to ${label}.`
    : `There is no ${label} worker here.`
  const connect = running || installable?.has(service) ? service : null
  // Without a host that everybody knows, a name leads nowhere.
  const host = publicHostOf(service)
  if (host === null)
    return { ...usual, ready: false, description: hint, hint, connect }
  return {
    ...usual,
    // The host is named: a worker can be set to a server of its own.
    description: `Clone ${path} from ${host} with this computer’s Git sign-in`,
    hint: `${hint} A name is looked for at ${host}.`,
    connect,
    byAddress: true,
  }
}

export function listProjectSources(
  input: ProjectSourcesInput,
): readonly ProjectSource[] {
  const caps = input.capabilities
  const toClone = !caps.cloneProjects
    ? NEWER_HARNESS
    : !caps.cloneRepositories
      ? NEWER_IDE
      : null
  const toCreate = !caps.createNewProjects
    ? NEWER_HARNESS
    : !caps.createRepositories
      ? NEWER_IDE
      : null
  const services = new Set([
    ...ALWAYS_LISTED,
    ...caps.repositorySources.map(({ worker }) => worker),
  ])
  return [
    sourceWith(
      {
        id: 'new',
        title: 'New project',
        description: 'Start a new Git repository from a name',
        searchTerms: ['create', 'empty', 'repository', 'git init'],
      },
      caps.loaded,
      toCreate,
    ),
    sourceWith(
      {
        id: 'local',
        title: 'Local folder',
        description: 'Browse a folder on disk',
        searchTerms: ['directory', 'browse'],
      },
      // It works with every harness.
      true,
      null,
    ),
    sourceWith(
      {
        id: 'url',
        title: 'Git URL',
        description: 'Clone from a remote URL',
        searchTerms: ['clone', 'remote', 'repository', 'repo'],
      },
      caps.loaded,
      toClone,
    ),
    ...sortAddProjectProviderSources(
      [...services].map((service) => serviceSource(service, input, toClone)),
    ),
  ]
}
