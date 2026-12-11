import type { Host } from '@iii-dev/console-ui'
import type {
  CaseResponse,
  ConfigResponse,
  FixesListResponse,
  IngestResponse,
  FixResponse,
  OpportunitiesResponse,
  Opportunity,
  RunSource,
  RunsListResponse,
  TargetedScenario,
} from './types'
import type { RetryFrom } from './model'

const TIMEOUT_MS = 30_000

export function createEvalApi(host: Pick<Host, 'iii'>) {
  const call = <T>(id: string, payload: Record<string, unknown> = {}) =>
    host.iii.call<T>(id, payload, { timeoutMs: TIMEOUT_MS })
  return {
    config: () => call<ConfigResponse>('eval::config'),
    configure: (patch: Record<string, unknown>) => call<{ config: ConfigResponse['config'] }>('eval::configure', patch),
    ingest: () => call<IngestResponse>('eval::ingest'),
    runs: (opts: { limit: number; offset: number; source?: RunSource }) =>
      call<RunsListResponse>('eval::runs::list', opts),
    runCase: (key: string) => call<CaseResponse>('eval::runs::case', { key }),
    opportunities: () => call<OpportunitiesResponse>('eval::opportunities::list'),
    dismiss: (id: string, reason?: string) => call<{ opportunity: Opportunity }>('eval::opportunities::dismiss', { id, ...(reason ? { reason } : {}) }),
    restore: (id: string) => call<{ opportunity: Opportunity }>('eval::opportunities::restore', { id }),
    fixes: () => call<FixesListResponse>('eval::fixes::list'),
    fix: (id: string) => call<FixResponse>('eval::fixes::get', { id }),
    opportunity: (id: string) => call<{ opportunity: Opportunity }>('eval::opportunities::get', { id }),
    startFix: (input: { opportunity_id?: string; objective?: string; notes?: string; scenarios?: string[] }) =>
      call<FixResponse>('eval::fixes::start', { ...input, origin: 'console' }),
    cancelFix: (id: string) => call<FixResponse>('eval::fixes::cancel', { id }),
    retryFix: (id: string, from: RetryFrom, notes?: string, scenarios?: string[]) =>
      call<FixResponse>('eval::fixes::retry', { id, from, ...(notes ? { notes } : {}), ...(scenarios ? { scenarios } : {}) }),
    openPr: (id: string) => call<FixResponse>('eval::fixes::open-pr', { id }),
    probeScenario: (opportunity_id: string) => call<{ scenario: TargetedScenario }>('eval::scenarios::probe', { opportunity_id }),
    writeScenario: (opportunity_id: string, notes?: string) =>
      call<{ scenario: TargetedScenario }>('eval::scenarios::write', { opportunity_id, ...(notes ? { notes } : {}) }),
  }
}

export type EvalApi = ReturnType<typeof createEvalApi>
