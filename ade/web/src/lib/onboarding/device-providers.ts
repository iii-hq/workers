/**
 * Which providers sign in with a device code from the ADE, read from the
 * engine's function registry: a provider worker that registers
 * `provider::<id>::login::start` and `provider::<id>::login::poll` does,
 * with `login::cancel` when it can end a sign-in. The catalog's entries
 * (`DEVICE_PROVIDERS`, a subscription provider's `deviceLogin`) say the
 * same thing for a worker that is not running yet, and lend their words
 * (the plan, the site) to one that is.
 */
import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import {
  DEVICE_PROVIDERS,
  type DeviceProvider,
  SUBSCRIPTION_PROVIDERS,
} from './catalog'

const FUNCTIONS_LIST_FN = 'engine::functions::list'
const LIST_TIMEOUT_MS = 10_000
const PREFIX = 'provider::'
const LOGIN = /^provider::([^:]+)::login::(start|poll|cancel)$/

/** What the catalog knows of a device provider, by provider id. */
const CATALOG: ReadonlyMap<string, DeviceProvider> = new Map(
  [
    ...DEVICE_PROVIDERS,
    ...SUBSCRIPTION_PROVIDERS.flatMap((provider) =>
      provider.deviceLogin ? [provider.deviceLogin] : [],
    ),
  ].map((provider) => [provider.providerId, provider]),
)

/** The catalog's entry for a provider, when it has one. */
export function catalogDeviceProvider(
  providerId: string,
): DeviceProvider | undefined {
  return CATALOG.get(providerId)
}

/**
 * The device providers among `functionIds`, the catalog's words where it
 * has them, else the router's title and plain ones. Sorted by provider id.
 */
export function deviceProvidersFrom(
  functionIds: readonly string[],
  titles: ReadonlyMap<string, string> = new Map(),
): DeviceProvider[] {
  const found = new Map<string, Set<string>>()
  for (const id of functionIds) {
    const match = LOGIN.exec(id)
    if (!match) continue
    const [, providerId, action] = match
    const actions = found.get(providerId) ?? new Set<string>()
    actions.add(action)
    found.set(providerId, actions)
  }
  return [...found]
    .filter(([, actions]) => actions.has('start') && actions.has('poll'))
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([providerId, actions]) => {
      const cancel = actions.has('cancel')
        ? `${PREFIX}${providerId}::login::cancel`
        : undefined
      const known = CATALOG.get(providerId)
      if (known) {
        // The worker, not the catalog, says whether it can cancel.
        return { ...known, loginCancel: cancel }
      }
      const title = titles.get(providerId) ?? providerId
      return {
        providerId,
        worker: `provider-${providerId}`,
        title,
        plan: `your ${title} account`,
        site: title,
        loginStart: `${PREFIX}${providerId}::login::start`,
        loginPoll: `${PREFIX}${providerId}::login::poll`,
        loginCancel: cancel,
        // A worker that says `device_code` or `login_id` is read either way.
        handle: 'device_code',
      }
    })
}

/**
 * The device providers the engine serves now. An engine that cannot list
 * its functions, or lists none, knows no device provider: the catalog's
 * entries then stand for the workers that are not running.
 */
export async function discoverDeviceProviders(
  titles: ReadonlyMap<string, string> = new Map(),
): Promise<DeviceProvider[]> {
  const client = await getIiiClient()
  let functions: unknown
  try {
    const answer = await client.call<{ functions?: unknown }>(
      FUNCTIONS_LIST_FN,
      { prefix: PREFIX, include_internal: true },
      { timeoutMs: LIST_TIMEOUT_MS },
    )
    functions = answer?.functions
  } catch (error) {
    if (isFunctionNotFound(error)) return []
    throw error
  }
  if (!Array.isArray(functions)) return []
  const ids = functions.flatMap((row) =>
    row && typeof row === 'object' && typeof row.function_id === 'string'
      ? [row.function_id as string]
      : [],
  )
  return deviceProvidersFrom(ids, titles)
}

/**
 * The device sign-in to offer a provider: once its worker runs, only what
 * the registry confirms (an older worker without the functions gets none);
 * before, what the catalog promises for it.
 */
export function deviceProviderFor(
  providerId: string,
  installed: boolean,
  discovered: readonly DeviceProvider[],
): DeviceProvider | undefined {
  const live = discovered.find((entry) => entry.providerId === providerId)
  if (live) return live
  return installed ? undefined : CATALOG.get(providerId)
}
