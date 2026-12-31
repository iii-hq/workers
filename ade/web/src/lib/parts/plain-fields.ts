/** Each field of what a worker hands over, once and as it stands: its own, a
 *  plain value, none unknown. Throws at the call that got it wrong. */
export function plainFields(
  from: unknown,
  fields: readonly string[],
  call: string,
): Partial<Record<string, unknown>> {
  if (typeof from !== 'object' || from === null || Array.isArray(from))
    throw new Error(`${call}: an object with ${fields.join(', ')} is expected`)
  const raw: Partial<Record<string, unknown>> = Object.create(null)
  for (const field of Reflect.ownKeys(from)) {
    if (typeof field !== 'string' || !fields.includes(field))
      throw new Error(
        `${call}: ${String(field)} is no field; there are ${fields.join(', ')}`,
      )
    const own = Object.getOwnPropertyDescriptor(from, field)
    if (!own || !('value' in own))
      throw new Error(`${call}: ${field} is a plain value`)
    raw[field] = own.value
  }
  return raw
}
