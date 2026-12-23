import { z } from 'zod'
import type { WorkerSummary } from '@/components/chat/engine/parsers'
import type { ExtensionIii } from '@/types/injectable-ui'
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

let nextHandler = 0

/** Observe before the first read. A notification only invalidates the report. */
export function watchUpdateReport(
  iii: ExtensionIii,
  namespace: string,
  publish: (report: unknown) => void,
) {
  let connected = false
  let revision = 0
  const refresh = async () => {
    if (!connected) return
    const mine = ++revision
    const value = await iii
      .call('package-updates::status', {}, { namespace, timeoutMs: 3000 })
      .catch(() => null)
    if (mine === revision) publish(value)
  }

  // Each pane needs its own target, even within the same browser tab.
  const handler = `iii::console::workers::update-report::${++nextHandler}`
  const off: (() => void)[] = []
  try {
    off.push(iii.on(handler, () => void refresh()))
    off.push(
      iii.observe(
        { function_id: 'package-updates::on-changed', namespace },
        `${handler}::${iii.browserId}`,
      ),
    )
  } catch {
    // Without an observer, the initial and reconnect reads still work.
  }
  // The SDK immediately delivers the current connection state.
  off.push(
    iii.addConnectionStateListener((state) => {
      connected = state === 'connected'
      if (connected) void refresh()
      else {
        revision++
        publish(null)
      }
    }),
  )

  return () => {
    connected = false
    revision++
    for (const dispose of off.reverse()) dispose()
  }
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
