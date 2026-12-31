/**
 * How far the clone of a project is, as the harness tells it with the project
 * (`clone` in `harness::projects::list` and `on-changed`), and what there is
 * to know about its repository once it is done (`repository`).
 *
 * The clone's phases, stages and their wording are T3 Code's
 * (packages/contracts/src/projectClone.ts and
 * packages/client-runtime/src/contractLabels.ts at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: read from the harness's own words, with two states and a stage T3 hasn't,
 * and with what a repository is missing once it is there.
 */
import { formatBytes } from '@/lib/attachments/shared'

export interface ProjectClone {
  id: string
  url: string
  path: string
  /** `waiting`, `running`, `failed`, `stopped`, `interrupted`, `unknown`. */
  state: string
  /** The `ide` worker's: goes up whenever this clone moves on. */
  revision: number
  stage?: string
  percent?: number
  received_bytes?: number
  bytes_per_second?: number
  /** By the engine's clock: when git last said something. */
  heard_at: number
  started_at: number
  failure?: { reason: string; message: string }
  /** The worker whose account it is cloned with: `github`. */
  account?: string
  /** The number the repository has there: another one isn't cloned instead. */
  repository_id?: number
}

export interface ProjectRepository {
  url?: string
  login_removed: boolean
  /** Repositories inside it that weren't fetched. */
  submodules: string[]
  submodule_count: number
  /** Files that Git LFS would have to download. */
  placeholders: number
  renamed_to?: string
}

type Wire = Record<string, unknown>

const record = (raw: unknown): Wire | null =>
  raw && typeof raw === 'object' && !Array.isArray(raw) ? (raw as Wire) : null
const text = (value: unknown) =>
  typeof value === 'string' && value.length > 0 ? value : undefined
const number = (value: unknown) =>
  typeof value === 'number' && Number.isFinite(value) ? value : undefined

export function parseProjectClone(raw: unknown): ProjectClone | undefined {
  const wire = record(raw)
  const id = text(wire?.id)
  const state = text(wire?.state)
  // Done is no longer a clone; the project has its folder.
  if (!wire || !id || !state || state === 'done') return undefined
  const failure = record(wire.failure)
  const percent = number(wire.percent)
  return {
    id,
    state,
    url: text(wire.url) ?? '',
    path: text(wire.path) ?? '',
    revision: number(wire.revision) ?? 0,
    stage: text(wire.stage),
    percent:
      percent === undefined
        ? undefined
        : Math.min(100, Math.max(0, Math.round(percent))),
    received_bytes: number(wire.received_bytes),
    bytes_per_second: number(wire.bytes_per_second),
    heard_at: number(wire.heard_at) ?? 0,
    started_at: number(wire.started_at) ?? 0,
    failure: failure
      ? {
          reason: text(failure.reason) ?? '',
          message: text(failure.message) ?? '',
        }
      : undefined,
    account: text(record(wire.account)?.worker),
    repository_id: number(record(wire.account)?.repository_id),
  }
}

export function parseProjectRepository(
  raw: unknown,
): ProjectRepository | undefined {
  const wire = record(raw)
  if (!wire) return undefined
  const submodules = Array.isArray(wire.submodules)
    ? wire.submodules.filter((name): name is string => typeof name === 'string')
    : []
  return {
    url: text(wire.url),
    login_removed: wire.login_removed === true,
    submodules,
    submodule_count: number(wire.submodule_count) ?? submodules.length,
    placeholders: number(wire.placeholders) ?? 0,
    renamed_to: text(wire.renamed_to),
  }
}

/**
 * Whether `held` is later than `next`, in the harness's own order: another
 * attempt starts later, within one nothing follows its end, and only then does
 * the revision count. After a crash the `ide` worker counts on from an older one.
 */
function isLater(held: ProjectClone, next: ProjectClone): boolean {
  if (held.started_at !== next.started_at)
    return held.started_at > next.started_at
  const goesOn = ({ state }: ProjectClone) =>
    state === 'waiting' || state === 'running'
  if (goesOn(held) !== goesOn(next)) return goesOn(next)
  return held.revision > next.revision
}

/**
 * Of two statuses of a project's clone, the newer one: an answer that was
 * under way can be older than what an event told meanwhile. The worker counts
 * from 1. Without a revision a status is the harness's own (the worker doesn't
 * answer, or has lost the clone): it stands until something else is said.
 */
export function newerClone(
  held: ProjectClone | undefined,
  next: ProjectClone | undefined,
): ProjectClone | undefined {
  return held &&
    next &&
    held.id === next.id &&
    held.revision > 0 &&
    next.revision > 0 &&
    isLater(held, next)
    ? held
    : next
}

type ProjectClonePhase = 'running' | 'failed' | 'cancelled'

export function projectClonePhase(
  clone: Pick<ProjectClone, 'state'>,
): ProjectClonePhase {
  if (clone.state === 'failed' || clone.state === 'interrupted') return 'failed'
  return clone.state === 'stopped' ? 'cancelled' : 'running'
}

const PROJECT_CLONE_STAGE_LABELS: Record<string, string> = {
  connecting: 'Connecting',
  counting: 'Counting objects',
  receiving: 'Receiving objects',
  resolving: 'Resolving deltas',
  checkout: 'Checking out files',
  finishing: 'Finishing',
}

/** After this long without a word from git, its last speed is none any more. */
export const CLONE_STALLED_AFTER_MS = 20_000

/** `quietMs`: since when this window has heard nothing new of it. */
export function projectCloneProgressSummary(
  clone: ProjectClone,
  quietMs = 0,
): string {
  if (clone.state === 'waiting') return 'Waiting for other clones'
  if (clone.state === 'unknown') return "The IDE worker doesn't answer"
  const parts = [
    PROJECT_CLONE_STAGE_LABELS[clone.stage ?? ''] ??
      PROJECT_CLONE_STAGE_LABELS.connecting,
  ]
  if (clone.percent !== undefined) parts.push(`${clone.percent}%`)
  if (quietMs >= CLONE_STALLED_AFTER_MS) parts.push('Stalled')
  else {
    if (clone.received_bytes) parts.push(formatBytes(clone.received_bytes))
    if (clone.bytes_per_second)
      parts.push(`${formatBytes(clone.bytes_per_second)}/s`)
  }
  return parts.join(' · ')
}

export function projectCloneError(clone: ProjectClone): string {
  if (clone.failure?.message) return clone.failure.message
  return clone.state === 'interrupted'
    ? 'The clone was interrupted.'
    : 'The clone failed.'
}

/** What the person has to know of a repository that has been cloned. */
export function repositoryNotes(
  repository: ProjectRepository | undefined,
): string[] {
  if (!repository) return []
  const notes: string[] = []
  const { submodules, submodule_count, placeholders } = repository
  if (repository.login_removed)
    notes.push('The login in the address was not used.')
  if (submodule_count > 0) {
    const names = submodules.slice(0, 3).join(', ')
    notes.push(
      `${submodule_count} ${submodule_count === 1 ? 'part comes' : 'parts come'} from other repositories and ${submodule_count === 1 ? 'was' : 'were'} not fetched${names ? `: ${names}${submodule_count > 3 ? ', …' : ''}` : ''}.`,
    )
  }
  if (placeholders > 0)
    notes.push(
      `${placeholders} ${placeholders === 1 ? 'file is' : 'files are'} only a placeholder, because Git LFS did not download ${placeholders === 1 ? 'it' : 'them'}.`,
    )
  if (repository.renamed_to)
    notes.push(`The repository is at ${repository.renamed_to} now.`)
  return notes
}
