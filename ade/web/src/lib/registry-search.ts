import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'
import { errorCode } from '@iii-dev/console-ui/format'
import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'

export type ManualSearchReason =
  | 'disabled'
  | 'missing'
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
    // Even a single global match can belong to another project.
    const id = await resolveConfigurationId(client, 'directory').catch(
      (error) => {
        if (isFunctionNotFound(error)) return null
        throw error
      },
    )
    if (id === null) return 'missing'
    const { value } = await client.call<{ value: unknown }>(
      'configuration::get',
      { id },
      { timeoutMs: 3000 },
    )
    if (!value || typeof value !== 'object' || Array.isArray(value))
      return 'unreadable'
    const enabled = Reflect.get(value, 'registry_search')
    // SkillsConfig defaults to true when a stored entry omits this field.
    if (enabled === undefined || enabled === true) return 'automatic'
    return enabled === false ? 'disabled' : 'invalid'
  } catch (error) {
    return errorCode(error)?.toLowerCase() === 'timeout'
      ? 'timeout'
      : 'unreadable'
  }
}
