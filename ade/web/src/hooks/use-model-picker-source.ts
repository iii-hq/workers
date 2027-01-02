import { useCallback, useEffect, useRef, useState } from 'react'
import { onEngineReturned } from '@/lib/engine-return'
import { onHarnessConfigSaved } from '@/lib/harness-config-events'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import {
  catalogKeysInRouterOrder,
  catalogRowsToModelOptions,
  fetchHarnessModels,
  fetchModelsCatalog,
  fetchProviderList,
  type ProviderListEntry,
  subscribeHarnessModelChanges,
  subscribeModelChanges,
  subscribeProviderChanges,
} from '@/lib/models-catalog'
import { subscribeObserved } from '@/lib/observe-events'
import type { ModelOption } from '@/types/chat'

/**
 * Populate model picker options from `models::list` when the real backend is
 * active; mock / playground keeps an empty option list.
 *
 * Models come exclusively from providers, so on the real backend a
 * successful-but-empty catalog yields an empty option list (the picker then
 * shows present-but-unconfigured providers as setup rows). When the engine is
 * unreachable (catalog fetch throws) the list stays empty.
 *
 * `presentProviders` is seeded by `router::provider::list`, then kept current
 * by provider/model/configuration events. There is no polling.
 *
 * `harnessAvailable` gates harness-owned RPCs until the worker is connected.
 *
 * The list belongs to a harness (chat harnesses D15). With `viaHarness` (the
 * engine has `harness::harnesses::models`) it is read from there for
 * `harness` (iii by default, whose list is the router's, row for row) and
 * re-read on `harness::harnesses::on-models-changed`. Without it, from
 * `llm-router` directly, as before harnesses.
 */
export function useModelPickerSource(
  backendId: string,
  harnessAvailable = true,
  {
    harness = DEFAULT_HARNESS_ID,
    viaHarness = false,
  }: { harness?: string; viaHarness?: boolean } = {},
): {
  modelOptions: ModelOption[]
  catalogKeys: string[]
  catalogLoading: boolean
  presentProviders: ProviderListEntry[]
  /** The harness the lists above were read for; `null` while there are none:
   *  before the first read, and after a switch whose read failed. */
  listHarness: string | null
  refresh: () => Promise<void>
} {
  const [modelOptions, setModelOptions] = useState<ModelOption[]>([])
  // Catalog keys in the router's order (its best model first), unlike the
  // picker's alphabetical list: the fallback for a new chat comes from here.
  const [catalogKeys, setCatalogKeys] = useState<string[]>([])
  const [presentProviders, setPresentProviders] = useState<ProviderListEntry[]>(
    [],
  )
  const [listHarness, setListHarness] = useState<string | null>(null)
  const providerEventVersion = useRef(0)
  /** Whose lists are kept, as `listHarness`, for the reads themselves. */
  const listed = useRef<string | null>(null)
  const [catalogLoading, setCatalogLoading] = useState(
    backendId === 'real' && harnessAvailable,
  )
  // The harness whose read finished last, either way. Between the harness
  // turning available, or another one, and the read's effect starting there
  // is one render where `catalogLoading` is still false: the chat would take
  // "no models" for that frame and dock its welcome composer, then centre it
  // again, or send a message that waits for the new harness's model.
  const [settledFor, setSettledFor] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    const version = ++providerEventVersion.current
    if (backendId !== 'real') {
      setModelOptions([])
      setCatalogKeys([])
      setCatalogLoading(false)
      return
    }
    if (!harnessAvailable) {
      setPresentProviders([])
      setModelOptions([])
      setCatalogKeys([])
      listed.current = null
      setListHarness(null)
      setSettledFor(null)
      setCatalogLoading(false)
      return
    }
    // Only a harness's first read shows as loading, and going back to one
    // whose list is still here ends what another one started. A background
    // re-read (a key was stored, a provider registered) keeps the current list
    // on screen: a loading picker is disabled, and a disabled picker closes
    // under the person configuring it.
    setCatalogLoading(listed.current !== harness)
    try {
      // Asked beside the lists, never after them: it only narrows them.
      // Only iii's groups are provider workers: another harness names its own.
      const runningRead =
        harness === DEFAULT_HARNESS_ID ? runningProviders() : null
      const [rows, providers] = viaHarness
        ? await fetchHarnessModels(harness).then(
            (list) => [list.rows, list.providers] as const,
          )
        : await Promise.all([fetchModelsCatalog(), fetchProviderList()])
      const running = await runningRead
      if (version !== providerEventVersion.current) return
      setPresentProviders(providers)
      const usable = withoutUnavailableProviders(rows, providers, running)
      setModelOptions(catalogRowsToModelOptions(usable))
      setCatalogKeys(catalogKeysInRouterOrder(usable))
      setListHarness(harness)
      listed.current = harness
    } catch {
      if (version !== providerEventVersion.current) return
      // A transient read failure must not silently replace an existing
      // selection. Another harness's list is none.
      if (listed.current !== harness) {
        listed.current = null
        setListHarness(null)
        setPresentProviders([])
        setModelOptions([])
        setCatalogKeys([])
      }
    } finally {
      if (version === providerEventVersion.current) {
        setCatalogLoading(false)
        setSettledFor(harness)
      }
    }
  }, [backendId, harnessAvailable, viaHarness, harness])

  useEffect(() => {
    void refresh()
    return () => {
      providerEventVersion.current += 1
    }
  }, [refresh])

  // Live updates: re-pull the catalog when the harness signals a model change
  // (provider configured/cleared, refresh_models, CLI edits). The harness
  // coalesces bursts; the short trailing debounce here collapses any remaining
  // back-to-back pushes into a single re-read.
  useEffect(() => {
    if (backendId !== 'real' || !harnessAvailable) return
    let disposed = false
    const disposers: (() => void)[] = []
    let timer: ReturnType<typeof setTimeout> | null = null

    const onModelsChanged = () => {
      providerEventVersion.current += 1
      if (timer !== null) clearTimeout(timer)
      timer = setTimeout(() => {
        timer = null
        void refresh()
      }, 150)
    }
    disposers.push(onEngineReturned(onModelsChanged))

    if (viaHarness) {
      // The list carries each group's `available`: a re-read is the update.
      void subscribeHarnessModelChanges(harness, onModelsChanged).then(
        (dispose) => {
          if (disposed) dispose()
          else disposers.push(dispose)
        },
      )
      return () => {
        disposed = true
        if (timer !== null) clearTimeout(timer)
        for (const d of disposers) d()
      }
    }

    // A provider's worker leaving (removed from setup, stopped) is no router
    // event: the router learns it on the next failed call. The engine says.
    void subscribeObserved('engine::on-workers-changed', {}, onModelsChanged, {
      handler: 'iii::console::model-picker::workers',
    })
      .then((dispose) => {
        if (disposed) dispose()
        else disposers.push(dispose)
      })
      .catch(() => undefined)

    void subscribeModelChanges(onModelsChanged).then((dispose) => {
      if (disposed) dispose()
      else disposers.push(dispose)
    })

    void subscribeProviderChanges(({ provider, op }) => {
      onModelsChanged()
      if (op === 'discovery') return
      setPresentProviders((current) => {
        const available = op !== 'unavailable'
        const existing = current.find((entry) => entry.id === provider)
        if (existing) {
          if (existing.available === available) return current
          return current.map((entry) =>
            entry.id === provider ? { ...entry, available } : entry,
          )
        }
        return [
          ...current,
          {
            id: provider,
            display_name: provider,
            supports_model_listing: true,
            credential_env_var: undefined,
            available,
          },
        ]
      })
    }).then((dispose) => {
      if (disposed) dispose()
      else disposers.push(dispose)
    })

    return () => {
      disposed = true
      if (timer !== null) clearTimeout(timer)
      for (const d of disposers) d()
    }
  }, [backendId, harnessAvailable, refresh, viaHarness, harness])

  useEffect(() => {
    if (backendId !== 'real' || !harnessAvailable) return
    return onHarnessConfigSaved(() => {
      void refresh()
    })
  }, [backendId, harnessAvailable, refresh])

  return {
    modelOptions,
    catalogKeys,
    catalogLoading:
      catalogLoading ||
      (backendId === 'real' && harnessAvailable && settledFor !== harness),
    presentProviders,
    listHarness,
    refresh,
  }
}

/**
 * The router keeps a provider's catalog after its worker is gone (removed, or
 * never started again), and still lists those models, reporting the provider
 * available until a call to it fails. None of them can answer: picking one
 * only fails the turn. A model is offered while its provider is not reported
 * unavailable and, when the engine's registry was read, while that provider
 * still registers its own `provider::<id>::` functions.
 */
export function withoutUnavailableProviders<Row extends { provider: string }>(
  rows: readonly Row[],
  providers: readonly { id: string; available?: boolean }[],
  running: ReadonlySet<string> | null = null,
): Row[] {
  const gone = new Set(
    providers
      .filter(
        (provider) =>
          provider.available === false ||
          (running !== null && !running.has(provider.id)),
      )
      .map((provider) => provider.id),
  )
  return gone.size === 0
    ? [...rows]
    : rows.filter((row) => !gone.has(row.provider))
}

const PROVIDER_FUNCTION = /^provider::([^:]+)::/

/**
 * The providers whose worker is connected: those registering
 * `provider::<id>::` functions. `null` when the engine cannot say (an older
 * engine, a failed read): then nothing is hidden on its account.
 */
async function runningProviders(): Promise<ReadonlySet<string> | null> {
  try {
    const client = await getIiiClient()
    const answer = await client.call<{
      functions?: { function_id?: unknown }[]
    }>(
      'engine::functions::list',
      { prefix: 'provider::', include_internal: true },
      { timeoutMs: 10_000 },
    )
    if (!Array.isArray(answer?.functions)) return null
    const ids = new Set<string>()
    for (const row of answer.functions) {
      const match =
        typeof row?.function_id === 'string'
          ? PROVIDER_FUNCTION.exec(row.function_id)
          : null
      if (match) ids.add(match[1])
    }
    // An engine that lists nothing at all says nothing about providers.
    return ids.size > 0 ? ids : null
  } catch {
    return null
  }
}
