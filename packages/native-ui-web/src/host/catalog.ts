/**
 * The catalogue (`@iii-dev/native-ui/catalog.json`) as lookups the browser
 * host needs: types by tag and name, props by tag and name (a type's own,
 * then the common ones), events, requests and enums. Browser-safe: no Node.
 */

import raw from '@iii-dev/native-ui/catalog.json'

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }
export type JsonObject = { [key: string]: Json }

export interface PropSpec {
  tag: number
  name: string
  type: string
  enum?: string
  default: Json
  doc?: string
}

export interface SlotSpec {
  slot: number
  name: string
  many: boolean
  template?: boolean
  doc?: string
}

export interface TypeSpec {
  tag: number
  name: string
  group: string
  consoleUi: string | null
  props: PropSpec[]
  events: string[]
  slots: SlotSpec[]
  data?: string
  /** What the SDK calls the handler of an event, where that isn't `on` and its name. */
  handlers?: Record<string, string>
}

export interface EventSpec {
  tag: number
  name: string
  args: string[]
  argsByType?: Record<string, string[]>
  doc: string
}

export interface RequestSpec {
  method: number
  name: string
  args: Record<string, string>
  result: string
  doc?: string
}

export interface OpSpec {
  code: number
  name: string
  fields: [string, string][]
  doc?: string
}

export interface Catalog {
  catalogVersion: number
  doc: string
  encoding: { current: string; text: string; doc: string }
  features: string[]
  limits: Record<string, number>
  valueTypes: Record<string, string>
  binding: { doc: string; key: string }
  enums: Record<string, string[]>
  events: EventSpec[]
  commonProps: PropSpec[]
  types: TypeSpec[]
  icons: { doc: string; names: string[] }
  remoteScreen: {
    doc: string
    wireKeys: string[]
    placeholders: Record<string, string>
    framePayload: Record<string, string>
  }
  protocol: {
    vmToHost: OpSpec[]
    hostToVm: OpSpec[]
    requests: RequestSpec[]
    errorCodes: string[]
    errorDoc: string
    env: Record<string, string | string[]>
    rootPage: string
  }
}

export const catalog = raw as unknown as Catalog

export const BINDING_KEY = catalog.binding.key

export const typesByTag = new Map(catalog.types.map((t) => [t.tag, t]))
export const typesByName = new Map(catalog.types.map((t) => [t.name, t]))
export const eventsByTag = new Map(catalog.events.map((e) => [e.tag, e]))
export const eventsByName = new Map(catalog.events.map((e) => [e.name, e]))
export const requestsByMethod = new Map(catalog.protocol.requests.map((r) => [r.method, r]))
const commonByTag = new Map(catalog.commonProps.map((p) => [p.tag, p]))
const commonByName = new Map(catalog.commonProps.map((p) => [p.name, p]))

const ownByTag = new Map(catalog.types.map((t) => [t.tag, new Map(t.props.map((p) => [p.tag, p]))]))
const ownByName = new Map(catalog.types.map((t) => [t.tag, new Map(t.props.map((p) => [p.name, p]))]))

/** The prop `tag` of type `typeTag` (its own, then the common ones). */
export function propOf(typeTag: number, tag: number): PropSpec | null {
  return ownByTag.get(typeTag)?.get(tag) ?? commonByTag.get(tag) ?? null
}

/** The prop `name` of type `typeTag` (its own, then the common ones). */
export function propByName(typeTag: number, name: string): PropSpec | null {
  return ownByName.get(typeTag)?.get(name) ?? commonByName.get(name) ?? null
}

export function slotSpec(typeTag: number, slot: number): SlotSpec | null {
  return typesByTag.get(typeTag)?.slots.find((s) => s.slot === slot) ?? null
}

export function slotName(typeTag: number, slot: number): string {
  return slotSpec(typeTag, slot)?.name ?? `slot${slot}`
}

/** The tag of a type by name (`'Text'` → 10); throws on a name the catalogue lacks. */
export function typeTag(name: string): number {
  const t = typesByName.get(name)
  if (!t) throw new Error(`native-ui-web: no catalogue type ${name}`)
  return t.tag
}

/** The tag of an event by name (`'press'` → 1). */
export function eventTag(name: string): number {
  const e = eventsByName.get(name)
  if (!e) throw new Error(`native-ui-web: no catalogue event ${name}`)
  return e.tag
}

/** The event names of a subscription mask. */
export function eventNames(mask: number): string[] {
  return catalog.events.filter((e) => mask & (1 << e.tag)).map((e) => e.name)
}

/** A prop value in readable form: an enum index as its name, the events mask as event names. */
export function readableValue(prop: PropSpec | null, value: Json | undefined): Json | undefined {
  if (!prop || value === null || value === undefined) return value
  if (prop.type === 'enum' && typeof value === 'number' && Number.isInteger(value)) {
    return catalog.enums[prop.enum ?? '']?.[value] ?? value
  }
  if (prop.name === 'events' && typeof value === 'number') return eventNames(value)
  return value
}

/** A readable value back as the wire has it (the inverse of `readableValue`): an enum name as its index, event names as the events mask. */
export function wireValue(prop: PropSpec, value: Json): Json {
  if (prop.type === 'enum' && typeof value === 'string') {
    const i = catalog.enums[prop.enum ?? '']?.indexOf(value) ?? -1
    return i >= 0 ? i : value
  }
  if (prop.name === 'events' && Array.isArray(value)) {
    let mask = 0
    for (const name of value) {
      const e = typeof name === 'string' ? eventsByName.get(name) : undefined
      if (e) mask |= 1 << e.tag
    }
    return mask
  }
  return value
}

/** Whether a wire value is a template binding (`{"$item": "field.path"}`). */
export function isBinding(value: unknown): value is { [BINDING_KEY]: string } {
  return (
    value !== null &&
    typeof value === 'object' &&
    !Array.isArray(value) &&
    typeof (value as Record<string, unknown>)[BINDING_KEY] === 'string'
  )
}

/** A wire value against its prop's catalogue type: why it is not one, or null. */
export function checkValue(prop: PropSpec, value: Json): string | null {
  if (value === null || isBinding(value)) return null
  const isInt = (v: unknown) => Number.isInteger(v) && (v as number) >= -2147483648 && (v as number) <= 2147483647
  const isStretch = (v: unknown) => Array.isArray(v) && v.length === 2 && v.every(isInt)
  switch (prop.type) {
    case 'bool':
      return typeof value === 'boolean' ? null : 'not a bool'
    case 'int':
      return isInt(value) ? null : 'not an int'
    case 'float':
    case 'dp':
      return typeof value === 'number' && Number.isFinite(value) ? null : 'not a number'
    case 'string':
    case 'icon':
      return typeof value === 'string' ? null : 'not a string'
    case 'strings':
      return Array.isArray(value) && value.every((v) => typeof v === 'string') ? null : 'not an array of strings'
    case 'padding':
      return typeof value === 'number' ||
        (Array.isArray(value) &&
          (value.length === 2 || value.length === 4) &&
          value.every((v) => typeof v === 'number'))
        ? null
        : 'not a padding'
    case 'enum':
      return isInt(value) && (value as number) >= 0 && (value as number) < (catalog.enums[prop.enum ?? '']?.length ?? 0)
        ? null
        : `not an index of ${prop.enum}`
    case 'textWrite':
      return Array.isArray(value) &&
        (value.length === 2 || (value.length === 3 && isStretch(value[2]))) &&
        typeof value[0] === 'string' &&
        isInt(value[1])
        ? null
        : 'not [text, count] or [text, count, [from, to]]'
    case 'lookWrite':
      return Array.isArray(value) &&
        value.length === 2 &&
        Array.isArray(value[0]) &&
        value[0].every((run) => Array.isArray(run) && run.length === 3 && run.every(isInt)) &&
        isInt(value[1])
        ? null
        : 'not [[[from, to, look], …], count]'
    default:
      return null
  }
}

/** The icon names every catalogue 3 host bundles. */
export const ICON_NAMES: readonly string[] = catalog.icons.names
