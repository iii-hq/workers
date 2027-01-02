const COVERED = '[covered]'
/** The field in JSON that is itself a string, however deep: `\"ip_address\":\"…`. */
const IN_JSON = /(ip_address\\*"\s*:\s*\\*")[^"\\]+/g

/**
 * An engine answer without its workers' IP addresses, for the raw pane and
 * its copy button. The card shows each one when it is pointed at.
 */
export function redactIpAddresses(
  value: unknown,
  seen: WeakSet<object> = new WeakSet(),
): unknown {
  if (typeof value === 'string') return value.replace(IN_JSON, `$1${COVERED}`)
  if (value === null || typeof value !== 'object') return value
  if (seen.has(value)) return '[circular]'
  seen.add(value)
  const out = Array.isArray(value)
    ? value.map((entry) => redactIpAddresses(entry, seen))
    : Object.fromEntries(
        Object.entries(value).map(([key, entry]) => [
          key,
          key === 'ip_address' && typeof entry === 'string' && entry
            ? COVERED
            : redactIpAddresses(entry, seen),
        ]),
      )
  seen.delete(value)
  return out
}
