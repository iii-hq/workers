import type {
  ProviderOptionChoice,
  ProviderOptionDescriptor,
} from '@/components/chat/model-picker/lib/types'

const text = (value: unknown) =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

function parseChoice(raw: unknown): ProviderOptionChoice[] {
  if (!raw || typeof raw !== 'object') return []
  const row = raw as Record<string, unknown>
  const id = text(row.id)
  if (!id) return []
  const description = text(row.description)
  return [
    {
      id,
      label: text(row.label) ?? id,
      ...(description ? { description } : {}),
      ...(row.isDefault === true ? { isDefault: true } : {}),
    },
  ]
}

/**
 * What can be chosen for a model: `option_descriptors` of a
 * `router::models::list` or `harness::harnesses::models` row. An entry this
 * console can't read is left out; `undefined` for a row without the field, from
 * a router or worker that only sends the older ones.
 */
export function parseOptionDescriptors(
  value: unknown,
): ProviderOptionDescriptor[] | undefined {
  if (!Array.isArray(value)) return undefined
  const seen = new Set<string>()
  return value.flatMap((raw): ProviderOptionDescriptor[] => {
    if (!raw || typeof raw !== 'object') return []
    const row = raw as Record<string, unknown>
    const id = text(row.id)
    if (!id || seen.has(id)) return []
    const description = text(row.description)
    const base = {
      id,
      label: text(row.label) ?? id,
      ...(description ? { description } : {}),
    }
    if (row.type === 'boolean') {
      seen.add(id)
      return [
        {
          ...base,
          type: 'boolean',
          ...(typeof row.currentValue === 'boolean'
            ? { currentValue: row.currentValue }
            : {}),
          ...(row.role === 'mode' ? { role: 'mode' } : {}),
        },
      ]
    }
    const options = Array.isArray(row.options)
      ? row.options.flatMap(parseChoice)
      : []
    if (row.type !== 'select' || options.length === 0) return []
    seen.add(id)
    const currentValue = text(row.currentValue)
    const injected = Array.isArray(row.promptInjectedValues)
      ? row.promptInjectedValues.flatMap((entry) => text(entry) ?? [])
      : []
    return [
      {
        ...base,
        type: 'select',
        options,
        ...(currentValue ? { currentValue } : {}),
        ...(injected.length > 0 ? { promptInjectedValues: injected } : {}),
        ...(row.role === 'mode' || row.role === 'reasoning'
          ? { role: row.role }
          : {}),
      },
    ]
  })
}
