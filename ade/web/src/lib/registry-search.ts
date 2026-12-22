import { resolveConfigurationFamily } from '@/lib/configuration-family'
import { getIiiClient } from '@/lib/iii-client'

/** The Directory owns this setting. Without a clear answer, leave the
 * public provider lookup to an explicit click. No user query leaves ADE. */
export async function automaticRegistrySearch(): Promise<boolean> {
  try {
    const client = await getIiiClient()
    const { configurations } = await client.call<{
      configurations: { id: string; metadata?: unknown }[]
    }>('configuration::list', {}, { timeoutMs: 3000 })
    const entry = resolveConfigurationFamily('iii-directory', configurations)
    if (entry.kind !== 'resolved') return false
    const { value } = await client.call<{ value: unknown }>(
      'configuration::get',
      { id: entry.id, raw: true },
      { timeoutMs: 3000 },
    )
    if (!value || typeof value !== 'object' || Array.isArray(value))
      return false
    const enabled = Reflect.get(value, 'registry_search')
    // SkillsConfig defaults to true when a stored entry omits this field.
    return enabled === undefined || enabled === true
  } catch {
    return false
  }
}
