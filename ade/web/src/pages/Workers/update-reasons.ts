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

// Never print provider-supplied messages or arbitrary error codes.
function callFailure(error: unknown) {
  const code =
    error && typeof error === 'object' && 'code' in error ? error.code : null
  switch (code) {
    case 'TIMEOUT':
      return 'timed out'
    case 'function_not_found':
      return 'was not found, check the provider registration'
    case 'FORBIDDEN':
    case 'NAMESPACE_FORBIDDEN':
      return 'was refused, check namespace and function permissions'
    default:
      return 'call failed, check the provider logs'
  }
}

let nextHandler = 0

/** Observe before the first read. A notification only invalidates the report. */
export function watchUpdateReport(
  iii: ExtensionIii,
  namespace: string,
  publish: (lookup: UpdateReasons) => void,
) {
  let connected = false
  let revision = 0
  const refresh = async () => {
    if (!connected) return
    const mine = ++revision
    let value: unknown
    try {
      value = await iii.call(
        'package-updates::status',
        {},
        { namespace, timeoutMs: 3000 },
      )
    } catch (error) {
      if (mine !== revision) return
      console.warn(
        `package-updates::status in namespace ${namespace} ${callFailure(error)}`,
      )
      publish(null)
      return
    }
    if (mine === revision) publish(updateReasons(value, namespace))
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
    console.warn(
      `Could not subscribe to package-updates::on-changed in namespace ${namespace}. Notes will refresh only on reconnect or when you reopen the view.`,
    )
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

export type UpdateReasons = ReturnType<typeof updateReasons>

/** Informational only. Match all three fields so a changed pin or a newer
 * registry release never inherits an old explanation. */
export function updateReasons(input: unknown, namespace: string) {
  if (input === null) return null
  const parsed = report.safeParse(input)
  if (!parsed.success) {
    const issue = parsed.error.issues[0]
    const field = issue.path.join('.') || 'report'
    console.warn(
      `package-updates::status in namespace ${namespace} returned invalid ${field} (${issue.code})`,
    )
    return null
  }
  return (
    row: Pick<DeclaredContainer, 'name' | 'version' | 'resolved'>,
    target: string | null,
  ) => {
    if (!target) return null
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
