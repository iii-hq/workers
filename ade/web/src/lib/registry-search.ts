import { resolveConfigurationFamily } from '@/lib/configuration-family'
import { getIiiClient } from '@/lib/iii-client'

export type ManualSearchReason =
  | 'disabled'
  | 'missing'
  | 'ambiguous'
  | 'invalid'
  | 'timeout'
  | 'unreadable'

/** The Directory owns this setting. Without a clear answer, leave the
 * public provider lookup to an explicit click. No user query leaves ADE. */
export async function readRegistrySearch(): Promise<
  'automatic' | ManualSearchReason
> {
  try {
    const client = await getIiiClient()
    const { configurations } = await client.call<{
      configurations: { id: string; metadata?: unknown }[]
    }>('configuration::list', {}, { timeoutMs: 3000 })
    const entry = resolveConfigurationFamily('iii-directory', configurations)
    if (entry.kind !== 'resolved') return entry.kind
    const { value } = await client.call<{ value: unknown }>(
      'configuration::get',
      { id: entry.id },
      { timeoutMs: 3000 },
    )
    if (!value || typeof value !== 'object' || Array.isArray(value))
      return 'unreadable'
    const enabled = Reflect.get(value, 'registry_search')
    // SkillsConfig defaults to true when a stored entry omits this field.
    if (enabled === undefined || enabled === true) return 'automatic'
    return enabled === false ? 'disabled' : 'invalid'
  } catch (error) {
    return (error as { code?: unknown } | null)?.code === 'TIMEOUT'
      ? 'timeout'
      : 'unreadable'
  }
}
