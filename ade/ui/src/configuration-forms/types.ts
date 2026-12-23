import type { JsonValue } from '@iii-dev/console-ui'

export type ConfigPath = readonly string[]

export interface Choice {
  value: string
  label: string
  description?: string
}

export interface VisibleWhen {
  /** Dotted path relative to the field's parent object. */
  path: string
  /** Show the field only while that value is one of these strings. */
  in: readonly string[]
}

interface FieldBase {
  path: ConfigPath
  label: string
  description?: string
  optional?: boolean
  /** Display-only condition; a hidden field keeps its stored value. */
  visibleWhen?: VisibleWhen
}

export interface TextFieldSpec extends FieldBase {
  kind: 'text' | 'password'
  placeholder?: string
  /** Render a multi-line textarea instead of a one-line input. `text` only. */
  multiline?: boolean
}

export interface NumberFieldSpec extends FieldBase {
  kind: 'number'
  min?: number
  max?: number
  step?: number
  /** Shown while unset (an optional field whose worker applies its own default). */
  placeholder?: string
}

/** Choices a bus function lists, read when the form opens (after the static `options`). */
export interface RemoteChoices {
  functionId: string
  /** Map the function's reply to choices; an unreadable reply maps to none. */
  choices(response: unknown): readonly Choice[]
}

export interface SelectFieldSpec extends FieldBase {
  kind: 'select'
  options: readonly Choice[]
  /** More choices from a running worker; the stored value stays selectable when it lists none. */
  optionsFrom?: RemoteChoices
  placeholder?: string
  /** The choices' values are JSON texts and the field stores the parsed value (`'true'` stores `true`). */
  json?: boolean
  /** With `json`: the choice shown while the key is absent. */
  defaultValue?: string
  /** The choice offered in place of a stored value that is none of them: what the worker reads such a value as. The first choice without it. */
  rawFallback?: string
  /** With `optional`: the row that clears the field. Defaults to `Not set`. */
  emptyLabel?: string
}

/**
 * A router model id (`provider::model`, or a bare id) chosen with the console's
 * model picker; `null`/absent means unset. With `thinkingKey` the picker's
 * reasoning-effort level is stored as a string under that sibling key (same
 * parent object as `path`), so the field declares two leaf paths.
 */
export interface ModelFieldSpec extends FieldBase {
  kind: 'model'
  thinkingKey?: string
  /** Level shown while `thinkingKey` is absent from the stored value. Defaults to `default`. */
  thinkingDefault?: string
  /** Shown while no model is set. Defaults to `Chat default`. */
  placeholder?: string
  /**
   * Unset resolves to the worker's automatic model (the default of the first
   * usable provider). The picker lists "Automatic · <model>" first and
   * choosing it removes the key; it never stores `null`.
   */
  automatic?: boolean
  /** With `automatic`: the sibling switch that limits the pick to providers on this machine. */
  localOnlyKey?: string
}

/**
 * A judge provider key (`typesafe`, `clef`…) picked from the `judge-<provider>`
 * workers registered next to the judge hub in `owner`'s namespace; unset
 * follows the caller's session, then the hub's default. With no usable judge
 * the field explains why and offers to install or start one.
 */
export interface JudgeProviderFieldSpec extends FieldBase {
  kind: 'judge-provider'
  /** A function the configured worker registers, to find its namespace. */
  owner: string
}

export interface SwitchFieldSpec extends FieldBase {
  kind: 'switch'
  defaultValue?: boolean
}

export interface StringListFieldSpec extends FieldBase {
  kind: 'string-list'
  itemLabel?: string
  addLabel?: string
  /** Muted text beside the Add button while the list is empty: what an empty list means. */
  emptyLabel?: string
  placeholder?: string
  options?: readonly Choice[]
  /** Entries most people want, each a switch in plain words above the list; the list then holds only the others. */
  common?: readonly Choice[]
  /** What an entry must match: its worker refuses the whole value otherwise, and names no field. `error` says it here. */
  entry?: { pattern: RegExp; error: string }
}

export interface DynamicMapFieldSpec extends FieldBase {
  kind: 'dynamic-map'
  keyLabel?: string
  valueLabel?: string
  addLabel?: string
  secretKeys?: readonly string[]
}

export interface FilterListFieldSpec extends FieldBase {
  kind: 'filter-list'
}

export interface PermissionRulesFieldSpec extends FieldBase {
  kind: 'permission-rules'
  addLabel?: string
}

/** A deliberately structured editor for worker fields whose contract accepts
 * any JSON value. It renders typed key/value and list controls; it never
 * exposes a raw JSON textarea or derives controls from JSON Schema. */
export interface StructuredValueFieldSpec extends FieldBase {
  kind: 'structured-value'
  addLabel?: string
  secretKeys?: readonly string[]
}

export interface ObjectFieldSpec extends FieldBase {
  kind: 'object'
  fields: readonly FormFieldSpec[]
  defaultValue?: Readonly<Record<string, JsonValue>>
  disabledValue?: JsonValue
}

export interface VariantOptionSpec {
  value: string
  label: string
  description?: string
  defaultValue: Readonly<Record<string, JsonValue>>
  fields: readonly FormFieldSpec[]
}

export interface VariantFieldSpec extends FieldBase {
  kind: 'variant'
  discriminator?: string
  contentKey?: string
  options: readonly VariantOptionSpec[]
}

export interface ObjectCollectionFieldSpec extends FieldBase {
  kind: 'object-list'
  itemLabel: string
  addLabel?: string
  emptyLabel?: string
  createItem: Readonly<Record<string, JsonValue>>
  fields: readonly FormFieldSpec[]
  summaryPaths?: readonly ConfigPath[]
}

export interface ObjectMapFieldSpec extends FieldBase {
  kind: 'object-map'
  itemLabel: string
  keyLabel?: string
  /** Joins the words and number of a new item's default key; default `_`. */
  keySeparator?: string
  addLabel?: string
  emptyLabel?: string
  createValue: Readonly<Record<string, JsonValue>>
  fields: readonly FormFieldSpec[]
  summaryPaths?: readonly ConfigPath[]
}

export type FormFieldSpec =
  | TextFieldSpec
  | NumberFieldSpec
  | SelectFieldSpec
  | ModelFieldSpec
  | JudgeProviderFieldSpec
  | SwitchFieldSpec
  | StringListFieldSpec
  | DynamicMapFieldSpec
  | FilterListFieldSpec
  | PermissionRulesFieldSpec
  | StructuredValueFieldSpec
  | ObjectFieldSpec
  | VariantFieldSpec
  | ObjectCollectionFieldSpec
  | ObjectMapFieldSpec

export interface FormSectionSpec {
  title: string
  description?: string
  fields: readonly FormFieldSpec[]
}

export interface WorkerConfigurationSpec {
  id: string
  title: string
  description: string
  /**
   * Older worker releases accepted their settings below a worker-named
   * envelope. When present, the form edits that inner object and migrates it
   * to the current flat shape on the first change.
   */
  legacyWrapper?: string
  sections: readonly FormSectionSpec[]
  /**
   * Explicit contract snapshot. The manifest test compares it with every
   * leaf path reachable through the declarative spec. It is intentionally
   * independent of JSON Schema: schemas validate drafts; they never generate
   * this UI.
   */
  expectedFields: readonly string[]
}

export const choice = (value: string, label?: string): Choice => ({
  value,
  label: label ?? value,
})
