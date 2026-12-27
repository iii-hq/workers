export const formatIds = {
  date: 'console-date-format',
  clock: 'console-clock-format',
} as const

export function isFormatConfiguration(entry: {
  id: string
  metadata?: unknown
}) {
  return (
    (entry.id === formatIds.date || entry.id === formatIds.clock) &&
    entry.metadata !== null &&
    typeof entry.metadata === 'object' &&
    'iii_console' in entry.metadata &&
    entry.metadata.iii_console === 'date-time'
  )
}
