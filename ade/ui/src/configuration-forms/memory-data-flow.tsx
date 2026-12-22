/* The section at the top of Memory's settings: for extraction and embeddings,
   what is sent, to whom, why that provider and whether it can cost money. It
   follows the draft, so the operator reads it before Save turns a remote call
   on. */

import {
  Badge,
  Button,
  type Host,
  type JsonValue,
  SettingsList,
  SettingsRow,
  SettingsSection,
  StatusPanel,
} from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useContext, useEffect, useRef } from 'react'
import {
  type Feature,
  featureView,
  type MemoryProviders,
  memoryProvidersFrom,
  providersRequest,
  templateNote,
} from './memory-providers'
import { ConfigurationHostContext } from './model-catalog'

const RPC_TIMEOUT_MS = 10_000
const HANDLER_ID = 'console-ui::memory-providers-changed'
/** A provider that comes, goes or changes its models changes the automatic
 * choice; Memory's own reload ends once a saved configuration is in use. */
const SOURCES = ['memory::on-config-change', 'router::provider::on-changed', 'router::models::on-changed'] as const

const FEATURES: { id: Feature; label: string; sends: string }[] = [
  {
    id: 'extraction',
    label: 'Extraction',
    sends:
      'After each turn, sends the new messages and related memories to a chat model that picks what to remember. Known secret formats are removed first.',
  },
  {
    id: 'embeddings',
    label: 'Embeddings',
    sends:
      'Sends each saved or edited memory, and each recall query, to an embedding model so recall can match by meaning.',
  },
]

interface Answer {
  /** The draft it answers, so an older answer is never shown for a newer draft. */
  key: string
  now: MemoryProviders | null
  /** The same draft with Local only off, asked for only while it blocks something. */
  withRemote: MemoryProviders | null
}

export function MemoryDataFlow({ value }: { value: JsonValue }) {
  const host = useContext(ConfigurationHostContext)
  return host ? <DataFlow host={host} value={value} /> : null
}

function DataFlow({ host, value }: { host: Host; value: JsonValue }) {
  const request = providersRequest(value)
  const key = JSON.stringify(request)
  const ask = async (payload: Record<string, JsonValue>) =>
    memoryProvidersFrom(await host.iii.call('memory::providers', payload, { timeoutMs: RPC_TIMEOUT_MS }))
  const { data, loading, error, refresh } = useWorkerLive<Answer>({
    iii: host.iii,
    sources: SOURCES,
    handlerId: HANDLER_ID,
    fetch: async () => {
      const now = await ask(request)
      const blocked = now && FEATURES.some(({ id }) => now[id].state === 'blocked')
      return { key, now, withRemote: blocked ? await ask({ ...request, local_only: false }) : null }
    },
  })

  // A changed draft asks again (the mount fetch is the hook's own), after a
  // pause so typing a model id does not ask once per letter.
  const asked = useRef(key)
  useEffect(() => {
    if (asked.current === key) return
    const timer = window.setTimeout(() => {
      asked.current = key
      refresh()
    }, 250)
    return () => window.clearTimeout(timer)
  }, [key, refresh])

  const failed = error !== null || (data !== null && data.now === null)
  const current = data?.key === key ? data : null
  return (
    <SettingsSection
      title="Where your data goes"
      description="Follows the settings below as you change them. Nothing changes until you save."
    >
      {failed ? (
        <StatusPanel
          variant="warn"
          role="status"
          headline="Could not check the providers"
          detail="The memory worker did not answer, or is too old to say where data goes."
          action={
            <Button type="button" variant="ghost" size="sm" aria-busy={loading} onClick={refresh}>
              Retry
            </Button>
          }
        />
      ) : (
        <SettingsList data-dividers="all">
          {FEATURES.map(({ id, label, sends }) => {
            const view = current?.now ? featureView(id, current.now[id], current.withRemote?.[id]) : null
            const note = templateNote(id, value)
            return (
              <SettingsRow
                key={id}
                data-memory-feature={id}
                label={label}
                description={sends}
                meta={
                  <span aria-live="polite" className="console-worker-config-flow">
                    {view ? view.lines.map((line) => <span key={line}>{line}</span>) : <span>Checking providers</span>}
                    {note ? <span>{note}</span> : null}
                    {view?.problem ? <span className="console-worker-config-flow-problem">{view.problem}</span> : null}
                  </span>
                }
                control={view ? <Badge variant={view.badge.variant}>{view.badge.label}</Badge> : null}
                layout="inline"
              />
            )
          })}
        </SettingsList>
      )}
    </SettingsSection>
  )
}
