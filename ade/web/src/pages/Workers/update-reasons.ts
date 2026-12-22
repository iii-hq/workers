import { z } from 'zod'
import type { WorkerSummary } from '@/components/chat/engine/parsers'
import { isEngineLive } from './api/workers'
import type { DeclaredContainer, ProjectList, Status } from './compose-api'
import { channelOf } from './model'

// The report carries no project ID. Only use a namespace that Compose
// lists for this file alone, and check liveness before merging in Compose rows.
export function updateProvider(
  workers: readonly Pick<
    WorkerSummary,
    'name' | 'id' | 'status' | 'namespace'
  >[],
  status: Status | null,
  list: ProjectList | null,
  file: string | undefined,
) {
  const namespace = status?.namespace
  if (!namespace?.trim() || !file || status?.file !== file) return null
  const projects = list?.projects?.filter((p) => p.namespace === namespace)
  if (projects?.length !== 1 || projects[0].file !== file) return null
  const providers = workers.filter(
    (w) =>
      w.name === 'package-updates' &&
      w.namespace === namespace &&
      isEngineLive(w.status),
  )
  return providers.length === 1 && providers[0].id
    ? { id: providers[0].id, namespace }
    : null
}

const report = z.object({
  checkedAt: z.iso.datetime({ offset: true }),
  packages: z
    .array(
      z.object({
        name: z.string().min(1),
        current: z.string().min(1),
        latest: z.string().nullable(),
        reason: z.string().trim().min(1).max(500),
      }),
    )
    .max(1000),
})

/** Informational only. Match all three fields so a changed pin or a newer
 * registry release never inherits an old explanation. */
export function updateReasons(input: unknown) {
  const parsed = report.safeParse(input)
  return (
    row: Pick<DeclaredContainer, 'name' | 'version' | 'resolved'>,
    target: string | null,
  ) => {
    if (!parsed.success || !target) return null
    const current = channelOf(row.version) ? row.resolved : row.version
    const matches = parsed.data.packages.filter(
      (item) =>
        item.name === row.name &&
        item.current === current &&
        item.latest === target,
    )
    return matches.length === 1
      ? { reason: matches[0].reason, checkedAt: parsed.data.checkedAt }
      : null
  }
}
