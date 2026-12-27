import type { JsonValue } from '@iii-dev/console-ui'

/** Opens the page on a schedule an agent set (the palette source), on the
    saved ones or the editor of one of them (a chat's side panel), or straight
    into the editor of a new one (the setup-time command). */
export type CronPanelContext =
  | { action: 'new' }
  | { action: 'schedule'; observerId: string }
  | { action: 'saved'; id?: string }

function asRecord(value: JsonValue): Record<string, JsonValue> | null {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? value
    : null
}

export function parseCronPanelContext(
  value: JsonValue,
): CronPanelContext | null {
  const record = asRecord(value)
  if (!record) return null
  if (record.action === 'new') return { action: 'new' }
  if (record.action === 'saved')
    return typeof record.id === 'string' && record.id !== ''
      ? { action: 'saved', id: record.id }
      : { action: 'saved' }
  if (
    record.action === 'schedule' &&
    typeof record.observerId === 'string' &&
    record.observerId !== ''
  )
    return { action: 'schedule', observerId: record.observerId }
  return null
}
