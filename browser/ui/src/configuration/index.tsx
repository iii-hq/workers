/**
 * Purpose-built configuration editor for the browser worker. The Console
 * retains ownership of dirty tracking, validation, save, reset, and the
 * unsaved-change guard; this component only edits the JSON draft.
 */

import {
  Badge,
  Button,
  Card,
  type ConfigFormProps,
  ConfirmDialog,
  type ExtensionIii,
  IconButton,
  Input,
  type JsonValue,
  Select,
  SettingsList,
  SettingsRow,
  SettingsSection,
  StatusDot,
  StatusPanel,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from '@iii-dev/console-ui'
import { formatBytes, formatDuration } from '@iii-dev/console-ui/format'
import { useContainerNarrow } from '@iii-dev/console-ui/hooks'
import { Gauge, Monitor, Rocket, ScanText, ShieldCheck, Timer } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { clearAllBrowserData, errorMessage } from '../lib/browser'
import {
  booleanLiteralForRawValue,
  isEnvironmentValue,
  isRawTypedValue,
  numberLiteralForRawValue,
  selectLiteralForRawValue,
} from './template-values'

type JsonObject = { [key: string]: JsonValue }
export type SectionId = 'launch' | 'viewport' | 'limits' | 'behavior' | 'access' | 'scraping'
type FieldPath = string | readonly string[]
type OriginCapability = 'access' | 'downloads' | 'uploads' | 'scripting'
type OriginDecision = 'allow' | 'deny'

const CONFIG_NARROW_BELOW = 660
const LEGACY_WRAPPER = 'browser'
const BROWSER_OWNED_TOP_LEVEL_FIELDS = [
  'engine',
  'executable',
  'data_dir',
  'headless',
  'max_sessions',
  'console_buffer',
  'network_buffer',
  'viewport_width',
  'viewport_height',
  'default_timeout_ms',
  'max_timeout_ms',
  'inactive_after_ms',
  'screenshot_quality',
  'frame_density',
  'live_view_quality',
  'live_view',
  'live_view_ice_servers',
  'live_view_max_kbps',
  'allowed_schemes',
  'max_snapshot_nodes',
  'render_pdf_max_bytes',
  'render_pdf_max_concurrent',
  'render_pdf_timeout_ms',
  'default_origin_policy',
  'origin_policies',
  'allow_history_access',
  'allow_cookie_import',
  'allow_attach',
  'allowed_proxies',
  'blocked_hosts',
  'allowed_hosts',
  'scrapling',
  // Legacy projection fields remain accepted by the Rust parser.
  'allow_loopback',
  'max_bulk_concurrency',
] as const
const DEFAULTS = {
  engine: 'chromium',
  executable: '',
  data_dir: './data/browser',
  headless: true,
  max_sessions: 4,
  console_buffer: 500,
  network_buffer: 500,
  viewport_width: 1280,
  viewport_height: 800,
  default_timeout_ms: 30_000,
  max_timeout_ms: 120_000,
  inactive_after_ms: 1_800_000,
  screenshot_quality: 60,
  frame_density: 2,
  live_view_quality: 70,
  live_view: 'screencast',
  live_view_max_kbps: 25_000,
  allowed_schemes: ['http', 'https', 'file'],
  max_snapshot_nodes: 2_000,
  render_pdf_max_bytes: 49_283_072,
  render_pdf_max_concurrent: 2,
  render_pdf_timeout_ms: 90_000,
  allow_history_access: true,
  allow_cookie_import: true,
  allow_attach: false,
  allowed_proxies: [] as string[],
  blocked_hosts: [] as string[],
  allowed_hosts: [] as string[],
  scrapling: {
    security_mode: 'safe',
    chromium_executable: '',
    allow_loopback: false,
    defaults: {
      impersonate: 'chrome',
      headless: true,
      network_idle: false,
      proxy: '',
      include_html: false,
    },
    max_bulk_concurrency: 5,
    max_sessions: 8,
    session_idle_timeout_s: 900,
    adaptive_storage_path: './data/scrapling/elements.db',
    adaptive_max_bytes: 268_435_456,
    inject_guidance: true,
  },
} as const

/** The worker's own description of `frame_density` (config.rs). */
const ENGINE_BINARY_LABEL: Record<string, string> = {
  lightpanda: 'Lightpanda executable',
  obscura: 'Obscura executable',
}
const ENGINE_BINARY_PLACEHOLDER: Record<string, string> = {
  lightpanda: 'Auto-detect `lightpanda` on PATH',
  obscura: 'Auto-detect `obscura` on PATH',
}
const FRAME_DENSITY_HINT =
  'From 1 to 3. Use 1 on small hosts with many tabs. Applies on next launch.'

const FIELD_SECTION: Record<string, SectionId> = {
  engine: 'launch',
  executable: 'launch',
  data_dir: 'launch',
  headless: 'launch',
  max_sessions: 'launch',
  allow_attach: 'launch',
  viewport_width: 'viewport',
  viewport_height: 'viewport',
  screenshot_quality: 'viewport',
  frame_density: 'viewport',
  live_view_quality: 'viewport',
  live_view: 'viewport',
  live_view_ice_servers: 'viewport',
  live_view_max_kbps: 'viewport',
  console_buffer: 'limits',
  network_buffer: 'limits',
  max_snapshot_nodes: 'limits',
  render_pdf_max_bytes: 'limits',
  render_pdf_max_concurrent: 'limits',
  render_pdf_timeout_ms: 'limits',
  default_timeout_ms: 'behavior',
  max_timeout_ms: 'behavior',
  inactive_after_ms: 'behavior',
  allowed_schemes: 'behavior',
  default_origin_policy: 'access',
  origin_policies: 'access',
  allow_history_access: 'access',
  allow_cookie_import: 'access',
  allowed_proxies: 'access',
  blocked_hosts: 'access',
  allowed_hosts: 'access',
  scrapling: 'scraping',
}

const ORIGIN_CAPABILITIES: ReadonlyArray<{
  key: OriginCapability
  label: string
  description: string
}> = [
  {
    key: 'access',
    label: 'Page access',
    description: 'Open and read pages from this origin.',
  },
  {
    key: 'downloads',
    label: 'Downloads',
    description: 'Download files exposed by this origin.',
  },
  {
    key: 'uploads',
    label: 'Uploads',
    description: 'Send local files to this origin.',
  },
  {
    key: 'scripting',
    label: 'Scripting',
    description: 'Run page scripts and evaluations.',
  },
]

function asObject(value: JsonValue | undefined): JsonObject {
  return value && typeof value === 'object' && !Array.isArray(value) ? { ...value } : {}
}

export function browserConfigurationValue(root: JsonValue): JsonObject {
  const object = asObject(root)
  if (!Object.hasOwn(object, LEGACY_WRAPPER)) return object
  return asObject(object[LEGACY_WRAPPER])
}

export function migrateBrowserConfiguration(root: JsonValue, nextValue: JsonObject): JsonObject {
  const object = asObject(root)
  if (!Object.hasOwn(object, LEGACY_WRAPPER)) return nextValue

  const migrated = { ...object }
  delete migrated[LEGACY_WRAPPER]
  for (const field of BROWSER_OWNED_TOP_LEVEL_FIELDS) delete migrated[field]
  return { ...migrated, ...nextValue }
}

function stringValue(value: JsonValue | undefined, fallback = ''): string {
  return typeof value === 'string' ? value : fallback
}

function numberValue(value: JsonValue | undefined, fallback: number): number {
  if (typeof value === 'number') return value
  return typeof value === 'string' ? numberLiteralForRawValue(value, fallback) : fallback
}

function booleanValue(value: JsonValue | undefined, fallback: boolean): boolean {
  if (typeof value === 'boolean') return value
  return typeof value === 'string' ? booleanLiteralForRawValue(value, fallback) : fallback
}

function pathParts(field: FieldPath): readonly string[] {
  return typeof field === 'string' ? [field] : field
}

function fieldName(field: FieldPath): string {
  return pathParts(field).join('.')
}

function pointer(field: FieldPath) {
  return `/${pathParts(field)
    .map((part) => part.replaceAll('~', '~0').replaceAll('/', '~1'))
    .join('/')}`
}

/**
 * What a number field's text stores: a non-negative number (an integer
 * unless `decimals`), or the text itself when it is not one, so an
 * environment template such as `${FRAME_DENSITY:2}` survives the round trip.
 * Empty clears the field.
 */
export function numberFromInput(raw: string, decimals = false): JsonValue | undefined {
  if (raw.trim() === '') return undefined
  const parsed = Number(raw)
  const usable = Number.isFinite(parsed) && parsed >= 0 && (decimals || Number.isInteger(parsed))
  return usable ? parsed : raw
}

function fieldError(errors: ConfigFormProps['errors'], field: FieldPath) {
  const base = pointer(field)
  return errors?.get(base) ?? [...(errors?.entries() ?? [])].find(([path]) => path.startsWith(`${base}/`))?.[1]
}

function formatCount(value: number) {
  return new Intl.NumberFormat('en-US').format(value)
}

/** A timeout of 0 means the feature is off, not "0ms". */
const durationLabel = (ms: number) => (ms === 0 ? 'off' : formatDuration(ms))

function Field({
  label,
  hint,
  error,
  children,
}: {
  label: ReactNode
  hint?: ReactNode
  error?: ReactNode
  children: ReactNode
}) {
  return (
    <SettingsRow
      className="br-cfg-field-row"
      layout="auto"
      label={label}
      description={hint}
      meta={
        error ? (
          <span className="br-cfg-error" role="alert">
            {error}
          </span>
        ) : undefined
      }
      control={<div className="br-cfg-row-control">{children}</div>}
    />
  )
}

function RawTypedValue({
  id,
  name,
  label,
  value,
  replacementLabel,
  error,
  errorId,
  onChange,
  onUseLiteral,
}: {
  id: string
  name: string
  label: string
  value: string
  replacementLabel: string
  error?: string
  errorId?: string
  onChange(next: string): void
  onUseLiteral(): void
}) {
  const environmentBacked = isEnvironmentValue(value) || /^\$\{[^}]*$/.test(value)
  return (
    <div className="br-cfg-template-control" data-environment-template={environmentBacked ? 'true' : 'false'}>
      <Badge className="br-cfg-template-kind">{environmentBacked ? 'Environment' : 'Custom value'}</Badge>
      <Input
        id={id}
        name={name}
        data-field={name}
        className="br-cfg-input br-cfg-template-input"
        type="text"
        value={value}
        preserveCase
        spellCheck={false}
        autoComplete="off"
        aria-label={`${label} raw value`}
        aria-invalid={Boolean(error)}
        aria-describedby={errorId}
        onChange={onChange}
      />
      <Button
        variant="ghost"
        size="sm"
        onClick={onUseLiteral}
        aria-label={`Replace ${label} environment value with ${replacementLabel}`}
      >
        Use {replacementLabel}
      </Button>
    </div>
  )
}

function TextField({
  field,
  label,
  value,
  placeholder,
  hint,
  error,
  onChange,
}: {
  field: FieldPath
  label: string
  value: string
  placeholder?: string
  hint?: ReactNode
  error?: string
  onChange: (value: string) => void
}) {
  const name = fieldName(field)
  const id = `br-cfg-${name.replaceAll('.', '-')}`
  const errorId = error ? `${id}-error` : undefined
  return (
    <Field
      label={<label htmlFor={id}>{label}</label>}
      hint={hint}
      error={error ? <span id={errorId}>{error}</span> : undefined}
    >
      <Input
        id={id}
        name={name}
        data-field={name}
        className="br-cfg-input"
        value={value}
        preserveCase
        spellCheck={false}
        autoComplete="off"
        placeholder={placeholder}
        aria-invalid={Boolean(error)}
        aria-describedby={errorId}
        onChange={onChange}
      />
    </Field>
  )
}

function NumberField({
  field,
  label,
  value,
  placeholder,
  min = 0,
  max,
  step,
  hint,
  error,
  onChange,
}: {
  field: FieldPath
  label: string
  value: JsonValue | undefined
  placeholder: number
  min?: number
  max?: number
  /** A fractional step (0.5) lets the field take decimals. */
  step?: number
  hint?: ReactNode
  error?: string
  onChange: (raw: string) => void
}) {
  const name = fieldName(field)
  const id = `br-cfg-${name.replaceAll('.', '-')}`
  const errorId = error ? `${id}-error` : undefined
  const replacement = isRawTypedValue(value) ? numberLiteralForRawValue(value, placeholder) : placeholder
  return (
    <Field
      label={<label htmlFor={id}>{label}</label>}
      hint={hint}
      error={error ? <span id={errorId}>{error}</span> : undefined}
    >
      {isRawTypedValue(value) ? (
        <RawTypedValue
          id={id}
          name={name}
          label={label}
          value={value}
          replacementLabel={String(replacement)}
          error={error}
          errorId={errorId}
          onChange={onChange}
          onUseLiteral={() => onChange(String(replacement))}
        />
      ) : (
        <Input
          id={id}
          name={name}
          data-field={name}
          className="br-cfg-input"
          type="number"
          min={min}
          max={max}
          step={step}
          inputMode={step !== undefined && !Number.isInteger(step) ? 'decimal' : 'numeric'}
          value={typeof value === 'number' ? String(value) : ''}
          preserveCase
          placeholder={String(placeholder)}
          aria-invalid={Boolean(error)}
          aria-describedby={errorId}
          onChange={onChange}
        />
      )}
    </Field>
  )
}

function CheckField({
  field,
  label,
  hint,
  value,
  fallback,
  error,
  onChange,
}: {
  field: FieldPath
  label: string
  hint: ReactNode
  value: JsonValue | undefined
  fallback: boolean
  error?: string
  onChange: (value: boolean | string) => void
}) {
  const name = fieldName(field)
  const id = `br-cfg-${name.replaceAll('.', '-')}`
  const errorId = error ? `${id}-error` : undefined
  const replacement = isRawTypedValue(value) ? booleanLiteralForRawValue(value, fallback) : fallback
  return (
    <SettingsRow
      className="br-cfg-check-row"
      layout="auto"
      label={<label htmlFor={id}>{label}</label>}
      description={hint}
      control={
        isRawTypedValue(value) ? (
          <RawTypedValue
            id={id}
            name={name}
            label={label}
            value={value}
            replacementLabel={replacement ? 'on' : 'off'}
            error={error}
            errorId={errorId}
            onChange={onChange}
            onUseLiteral={() => onChange(replacement)}
          />
        ) : (
          <Switch
            id={id}
            name={name}
            data-field={name}
            aria-label={label}
            aria-invalid={Boolean(error)}
            aria-describedby={errorId}
            checked={typeof value === 'boolean' ? value : fallback}
            onChange={(event) => onChange(event.target.checked)}
          />
        )
      }
      meta={
        error ? (
          <span id={errorId} className="br-cfg-error" role="alert">
            {error}
          </span>
        ) : undefined
      }
    />
  )
}

function CommaListField({
  field,
  label,
  hint,
  placeholder,
  value,
  error,
  onChange,
}: {
  field: 'allowed_schemes' | 'allowed_proxies' | 'blocked_hosts' | 'allowed_hosts'
  label: string
  hint: string
  placeholder: string
  value: string[]
  error?: string
  onChange: (value: string[]) => void
}) {
  const canonical = value.join(', ')
  const id = `br-cfg-${field}`
  const errorId = error ? `${id}-error` : undefined
  const [draft, setDraft] = useState(canonical)
  const lastEmitted = useRef(canonical)

  useEffect(() => {
    if (canonical === lastEmitted.current) return
    lastEmitted.current = canonical
    setDraft(canonical)
  }, [canonical])

  const update = (next: string) => {
    setDraft(next)
    const parsed = next
      .split(',')
      .map((item) => item.trim())
      .filter(Boolean)
    lastEmitted.current = parsed.join(', ')
    onChange(parsed)
  }

  return (
    <Field
      label={<label htmlFor={id}>{label}</label>}
      hint={hint}
      error={error ? <span id={errorId}>{error}</span> : undefined}
    >
      <Input
        id={id}
        name={field}
        data-field={field}
        className="br-cfg-input"
        value={draft}
        preserveCase
        spellCheck={false}
        autoComplete="off"
        placeholder={placeholder}
        aria-invalid={Boolean(error)}
        aria-describedby={errorId}
        onChange={update}
        onKeyDown={(event) => {
          if (event.key !== 'Enter') return
          event.preventDefault()
          event.currentTarget.blur()
        }}
      />
    </Field>
  )
}

/** A field's value as a list of strings, or the default when it holds none. */
function stringList(value: unknown, fallback: readonly string[]): string[] {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === 'string')
    : [...fallback]
}

function SelectField({
  field,
  label,
  value,
  options,
  hint,
  error,
  onChange,
}: {
  field: FieldPath
  label: string
  value: string
  options: ReadonlyArray<{ value: string; label: string }>
  hint?: ReactNode
  error?: string
  onChange: (value: string) => void
}) {
  const name = fieldName(field)
  const id = `br-cfg-${name.replaceAll('.', '-')}`
  const errorId = error ? `${id}-error` : undefined
  const knownValue = options.some((option) => option.value === value)
  const replacement = selectLiteralForRawValue(
    value,
    options.map((option) => option.value),
    options[0]?.value ?? '',
  )
  const replacementLabel = options.find((option) => option.value === replacement)?.label ?? replacement
  return (
    <Field
      label={<label htmlFor={id}>{label}</label>}
      hint={hint}
      error={error ? <span id={errorId}>{error}</span> : undefined}
    >
      {!knownValue ? (
        <RawTypedValue
          id={id}
          name={name}
          label={label}
          value={value}
          replacementLabel={replacementLabel}
          error={error}
          errorId={errorId}
          onChange={onChange}
          onUseLiteral={() => onChange(replacement)}
        />
      ) : (
        <Select
          id={id}
          name={name}
          data-field={name}
          className="br-cfg-select"
          value={value}
          options={[...options]}
          aria-invalid={Boolean(error)}
          aria-describedby={errorId}
          onChange={onChange}
        />
      )}
    </Field>
  )
}

function policyDecision(policy: JsonObject, capability: OriginCapability): '' | OriginDecision {
  const value = policy[capability]
  return value === 'allow' || value === 'deny' ? value : ''
}

function updatePolicy(policy: JsonObject, capability: OriginCapability, decision: string): JsonObject {
  const next = { ...policy }
  if (decision === 'allow' || decision === 'deny') {
    next[capability] = decision
  } else {
    delete next[capability]
  }
  return next
}

function PolicyControls({
  path,
  policy,
  errors,
  onChange,
}: {
  path: readonly string[]
  policy: JsonObject
  errors: ConfigFormProps['errors']
  onChange: (policy: JsonObject) => void
}) {
  return (
    <SettingsList className="br-cfg-policy-grid">
      {ORIGIN_CAPABILITIES.map((capability) => (
        <SelectField
          key={capability.key}
          field={[...path, capability.key]}
          label={capability.label}
          value={policyDecision(policy, capability.key)}
          options={[
            { value: '', label: 'Use inherited policy' },
            { value: 'allow', label: 'Allow' },
            { value: 'deny', label: 'Deny' },
          ]}
          hint={capability.description}
          error={fieldError(errors, [...path, capability.key])}
          onChange={(decision) => onChange(updatePolicy(policy, capability.key, decision))}
        />
      ))}
    </SettingsList>
  )
}

function DefaultOriginPolicy({
  value,
  errors,
  onChange,
}: {
  value: JsonObject
  errors: ConfigFormProps['errors']
  onChange: (value: JsonObject) => void
}) {
  const policy = asObject(value.default_origin_policy)
  const commit = (nextPolicy: JsonObject) => {
    const next = { ...value }
    if (Object.keys(nextPolicy).length === 0) delete next.default_origin_policy
    else next.default_origin_policy = nextPolicy
    onChange(next)
  }

  return (
    <Card className="br-cfg-policy-card" data-field="default_origin_policy" tabIndex={-1}>
      <div className="br-cfg-policy-head">
        <div>
          <h5>Fallback policy</h5>
          <p>For sites without their own rule. Unset means allowed.</p>
        </div>
      </div>
      <PolicyControls path={['default_origin_policy']} policy={policy} errors={errors} onChange={commit} />
    </Card>
  )
}

function OriginPolicies({
  value,
  errors,
  onChange,
}: {
  value: JsonObject
  errors: ConfigFormProps['errors']
  onChange: (value: JsonObject) => void
}) {
  const policies = asObject(value.origin_policies)
  const origins = Object.keys(policies)

  const commit = (nextPolicies: JsonObject) => {
    const next = { ...value }
    if (Object.keys(nextPolicies).length === 0) delete next.origin_policies
    else next.origin_policies = nextPolicies
    onChange(next)
  }

  const addOrigin = () => {
    let index = origins.length + 1
    let origin = origins.length === 0 ? 'example.com' : `origin-${index}.example`
    while (policies[origin] !== undefined) {
      origin = `origin-${++index}.example`
    }
    commit({ ...policies, [origin]: {} })
  }

  const renameOrigin = (from: string, raw: string) => {
    const to = raw
    if (to === from || policies[to] !== undefined) return
    const next: JsonObject = {}
    for (const origin of origins) {
      next[origin === from ? to : origin] = policies[origin]
    }
    commit(next)
  }

  return (
    <div className="br-cfg-origin-policies" data-field="origin_policies" tabIndex={-1}>
      <div className="br-cfg-origin-list">
        {origins.map((origin, index) => {
          const policy = asObject(policies[origin])
          const originError = fieldError(errors, ['origin_policies', origin])
          const originErrorId = originError ? `br-cfg-origin-${index}-error` : undefined
          return (
            // biome-ignore lint/suspicious/noArrayIndexKey: the stable row lets an origin key be renamed without remounting and losing input focus.
            <Card className="br-cfg-policy-card" key={index}>
              <div className="br-cfg-policy-head">
                <div className="br-cfg-origin-name">
                  <label htmlFor={`br-cfg-origin-${index}`}>Origin or hostname</label>
                  <Input
                    id={`br-cfg-origin-${index}`}
                    name={`origin_policies.${origin}.origin`}
                    value={origin}
                    className="br-cfg-input"
                    preserveCase
                    spellCheck={false}
                    autoComplete="off"
                    placeholder="https://app.example.com or example.com"
                    aria-invalid={Boolean(originError)}
                    aria-describedby={originErrorId}
                    onChange={(next) => renameOrigin(origin, next)}
                    onBlur={(event) => renameOrigin(origin, event.target.value.trim())}
                  />
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={`Remove origin policy for ${origin || 'unnamed origin'}`}
                  onClick={() => {
                    const next = { ...policies }
                    delete next[origin]
                    commit(next)
                  }}
                >
                  Remove
                </Button>
              </div>
              <PolicyControls
                path={['origin_policies', origin]}
                policy={policy}
                errors={errors}
                onChange={(nextPolicy) => commit({ ...policies, [origin]: nextPolicy })}
              />
              {originError ? (
                <p id={originErrorId} className="br-cfg-error" role="alert">
                  {originError}
                </p>
              ) : null}
            </Card>
          )
        })}
      </div>
      <Button variant="ghost" size="sm" className="br-cfg-policy-add" onClick={addOrigin}>
        Add origin policy
      </Button>
    </div>
  )
}

function ConfigSection({ title, description, children }: { title: string; description?: string; children: ReactNode }) {
  return (
    <SettingsSection className="br-cfg-section" title={title} description={description}>
      {children}
    </SettingsSection>
  )
}

const SECTION_ICONS: Record<SectionId, typeof Rocket> = {
  launch: Rocket,
  viewport: Monitor,
  limits: Gauge,
  behavior: Timer,
  access: ShieldCheck,
  scraping: ScanText,
}

/** The tab strip's entries: a label, and a one-line summary of the current
 * values for the hover title, so a glance at a tab says what it holds. */
function configSections(value: JsonObject): Array<{ id: SectionId; label: string; summary: string }> {
  const width = numberValue(value.viewport_width, DEFAULTS.viewport_width)
  const height = numberValue(value.viewport_height, DEFAULTS.viewport_height)
  const maxSessions = numberValue(value.max_sessions, DEFAULTS.max_sessions)
  const headless = booleanValue(value.headless, DEFAULTS.headless)
  const consoleBuffer = numberValue(value.console_buffer, DEFAULTS.console_buffer)
  const networkBuffer = numberValue(value.network_buffer, DEFAULTS.network_buffer)
  const timeout = numberValue(value.default_timeout_ms, DEFAULTS.default_timeout_ms)
  const sleepAfter = numberValue(value.inactive_after_ms, DEFAULTS.inactive_after_ms)
  const originCount = Object.keys(asObject(value.origin_policies)).length
  const history = booleanValue(value.allow_history_access, DEFAULTS.allow_history_access)
  const cookies = booleanValue(value.allow_cookie_import, DEFAULTS.allow_cookie_import)
  const scrapling = asObject(value.scrapling)
  return [
    {
      id: 'launch',
      label: 'Launch',
      summary: `${headless ? 'headless' : 'headful'} · ${maxSessions} live tabs`,
    },
    { id: 'viewport', label: 'Viewport', summary: `${width} × ${height}` },
    {
      id: 'limits',
      label: 'Capture limits',
      summary: `${formatCount(consoleBuffer)} console / ${formatCount(networkBuffer)} network entries`,
    },
    {
      id: 'behavior',
      label: 'Behavior',
      summary: `${durationLabel(timeout)} timeout · sleep ${durationLabel(sleepAfter)}`,
    },
    {
      id: 'access',
      label: 'Access policy',
      summary: `${originCount} origin ${originCount === 1 ? 'rule' : 'rules'} · ${history && cookies ? 'surfaces on' : 'restricted'}`,
    },
    {
      id: 'scraping',
      label: 'Scraping',
      summary: `${numberValue(scrapling.max_sessions, DEFAULTS.scrapling.max_sessions)} max · guidance ${booleanValue(scrapling.inject_guidance, DEFAULTS.scrapling.inject_guidance) ? 'on' : 'off'}`,
    },
  ]
}

/** The browser's "Clear browsing data" for everything, from Settings: wipes
 * the profile (every site's cookies, logins, storage, cache) and downloads.
 * Tabs stay and reopen signed out. Rendered only with a bus client. */
function ClearBrowserData({ iii }: { iii: ExtensionIii }) {
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [status, setStatus] = useState<string | null>(null)
  const clear = () => {
    setBusy(true)
    setStatus(null)
    void clearAllBrowserData(iii)
      .then(() => setStatus('Cleared. Tabs reopen signed out.'))
      .catch((error: unknown) => setStatus(`Couldn't clear: ${errorMessage(error)}`))
      .finally(() => setBusy(false))
  }
  return (
    <ConfigSection
      title="Browser data"
    >
      <StatusPanel
        variant="alert"
        headline="Clear browser data"
        detail={
          <>
            Signs you out of every site and deletes downloads. This can't be undone.
            <div className="br-cfg-danger-action">
              <Button variant="ghost" size="sm" disabled={busy} onClick={() => setConfirming(true)}>
                {busy ? 'Clearing' : 'Clear browser data'}
              </Button>
            </div>
          </>
        }
      />
      {status ? (
        <p className="br-cfg-hint" role="status">
          {status}
        </p>
      ) : null}
      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        title="Clear all browser data?"
        description="You'll be signed out of every site and downloads will be deleted. Tabs stay open."
        confirmLabel="Clear everything"
        onConfirm={clear}
      />
    </ConfigSection>
  )
}

export function BrowserConfigEditor({
  selection,
  value,
  errors,
  iii,
  onChange,
}: {
  selection: SectionId
  value: JsonObject
  errors: ConfigFormProps['errors']
  /** Bus client for actions (Clear browser data); absent in isolated renders. */
  iii?: ExtensionIii
  onChange: (value: JsonObject) => void
}) {
  const setString = (field: string, raw: string) => {
    const next = { ...value }
    if (raw === '') delete next[field]
    else next[field] = raw
    onChange(next)
  }

  const setNumber = (field: string, raw: string, decimals = false) => {
    const next = { ...value }
    const parsed = numberFromInput(raw, decimals)
    if (parsed === undefined) delete next[field]
    else next[field] = parsed
    onChange(next)
  }

  const setBoolean = (field: string, nextValue: boolean | string) => {
    onChange({ ...value, [field]: nextValue })
  }

  const setNestedString = (parent: string, field: string, raw: string) => {
    const block = asObject(value[parent])
    if (raw === '') delete block[field]
    else block[field] = raw
    onChange({ ...value, [parent]: block })
  }

  const setNestedNumber = (parent: string, field: string, raw: string) => {
    const block = asObject(value[parent])
    if (raw.trim() === '') delete block[field]
    else {
      const parsed = Number(raw)
      block[field] = Number.isInteger(parsed) && parsed >= 0 ? parsed : raw
    }
    onChange({ ...value, [parent]: block })
  }

  const setNestedBoolean = (parent: string, field: string, nextValue: boolean | string) => {
    onChange({
      ...value,
      [parent]: { ...asObject(value[parent]), [field]: nextValue },
    })
  }

  const setDeepString = (parent: string, child: string, field: string, raw: string) => {
    const block = asObject(value[parent])
    const nested = asObject(block[child])
    if (raw === '') delete nested[field]
    else nested[field] = raw
    block[child] = nested
    onChange({ ...value, [parent]: block })
  }

  const setDeepBoolean = (parent: string, child: string, field: string, nextValue: boolean | string) => {
    const block = asObject(value[parent])
    block[child] = { ...asObject(block[child]), [field]: nextValue }
    onChange({ ...value, [parent]: block })
  }

  /* The tab names the section; one lead line says what it covers. */
  const leads: Record<SectionId, string> = {
    launch: 'How the browser starts.',
    viewport: 'Page size and capture quality.',
    limits: 'What each tab keeps in memory.',
    behavior: 'Timeouts, tab sleep and allowed links.',
    access: 'What sites may do and read.',
    scraping: 'The separate scraping browser.',
  }

  return (
    <div data-section={selection}>
      <p className="br-cfg-lead">{leads[selection]}</p>
      {selection === 'launch' ? (
          <>
            <ConfigSection
              title="Browser process"
              description="Changes apply the next time the browser starts."
            >
              <SettingsList className="br-cfg-section-list">
                <SelectField
                  field="engine"
                  label="Engine"
                  value={stringValue(value.engine) || DEFAULTS.engine}
                  options={[
                    { value: 'chromium', label: 'Chromium — your Chrome, Chromium or Edge' },
                    { value: 'lightpanda', label: 'Lightpanda — fast and light, no rendering' },
                    { value: 'obscura', label: 'Obscura — light, with its own renderer' },
                  ]}
                  hint="Lightpanda has no live view or pick mode. Obscura may render pages differently from Chrome. Neither opens file:// pages."
                  error={fieldError(errors, 'engine')}
                  onChange={(next) => setString('engine', next)}
                />
                <TextField
                  field="executable"
                  label={
                    ENGINE_BINARY_LABEL[stringValue(value.engine)] ?? 'Browser executable'
                  }
                  value={stringValue(value.executable)}
                  placeholder={
                    ENGINE_BINARY_PLACEHOLDER[stringValue(value.engine)] ??
                    'Auto-detect Chrome, Chromium, or Edge'
                  }
                  hint="Only needed if auto-detect can't find it."
                  error={fieldError(errors, 'executable')}
                  onChange={(next) => setString('executable', next)}
                />
                <TextField
                  field="data_dir"
                  label="Browser data directory"
                  value={stringValue(value.data_dir)}
                  placeholder={DEFAULTS.data_dir}
                  hint="Cookies, logins, downloads and open tabs. Relative to the project folder."
                  error={fieldError(errors, 'data_dir')}
                  onChange={(next) => setString('data_dir', next)}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="Tabs"
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field="max_sessions"
                  label="Maximum live tabs"
                  value={value.max_sessions}
                  placeholder={DEFAULTS.max_sessions}
                  min={1}
                  hint="Beyond this, the oldest unwatched tab sleeps."
                  error={fieldError(errors, 'max_sessions')}
                  onChange={(next) => setNumber('max_sessions', next)}
                />
                <CheckField
                  field="headless"
                  label="Launch the browser headless"
                  hint="Runs without a visible window."
                  value={value.headless}
                  fallback={DEFAULTS.headless}
                  error={fieldError(errors, 'headless')}
                  onChange={(next) => setBoolean('headless', next)}
                />
                <CheckField
                  field="allow_attach"
                  label="Allow attaching to existing browsers"
                  hint="Attached tabs can use your real profile and logins."
                  value={value.allow_attach}
                  fallback={DEFAULTS.allow_attach}
                  error={fieldError(errors, 'allow_attach')}
                  onChange={(next) => setBoolean('allow_attach', next)}
                />
              </SettingsList>
              {booleanValue(value.allow_attach, DEFAULTS.allow_attach) ? (
                <StatusPanel
                  variant="warn"
                  headline="Attach mode is enabled"
                  detail="Only attach to browsers you trust."
                />
              ) : null}
            </ConfigSection>
            {iii ? <ClearBrowserData iii={iii} /> : null}
          </>
        ) : null}

        {selection === 'viewport' ? (
          <>
            <ConfigSection
              title="New tab size"
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field="viewport_width"
                  label="Width (pixels)"
                  value={value.viewport_width}
                  placeholder={DEFAULTS.viewport_width}
                  min={320}
                  error={fieldError(errors, 'viewport_width')}
                  onChange={(next) => setNumber('viewport_width', next)}
                />
                <NumberField
                  field="viewport_height"
                  label="Height (pixels)"
                  value={value.viewport_height}
                  placeholder={DEFAULTS.viewport_height}
                  min={240}
                  error={fieldError(errors, 'viewport_height')}
                  onChange={(next) => setNumber('viewport_height', next)}
                />
              </SettingsList>
              <div className="br-cfg-preview">
                <div
                  className="br-cfg-preview-frame"
                  style={{
                    aspectRatio: `${numberValue(value.viewport_width, DEFAULTS.viewport_width)} / ${numberValue(value.viewport_height, DEFAULTS.viewport_height)}`,
                  }}
                >
                  <span>
                    {numberValue(value.viewport_width, DEFAULTS.viewport_width)} ×{' '}
                    {numberValue(value.viewport_height, DEFAULTS.viewport_height)}
                  </span>
                </div>
                <p>Preview for new tabs.</p>
              </div>
            </ConfigSection>
            <ConfigSection
              title="Live view"
              description="Sharper frames use more bandwidth."
            >
              <SettingsList className="br-cfg-section-list">
                <SelectField
                  field="live_view"
                  label="Streaming"
                  value={stringValue(value.live_view) || DEFAULTS.live_view}
                  options={[
                    { value: 'screencast', label: 'Screencast — JPEG frames' },
                    { value: 'webrtc', label: 'Video — WebRTC (experimental)' },
                  ]}
                  hint="Video captures the tab inside Chromium and streams it peer-to-peer at up to 60 fps, with clicks, keys and hover sent back on the same connection; only the handshake goes through iii. Incognito tabs, attached browsers and the Lightpanda and Obscura engines keep the screencast. Applies when the browser next launches."
                  error={fieldError(errors, 'live_view')}
                  onChange={(next) => setString('live_view', next)}
                />
                {/* Shown while it has an error too, or a rejected value
                    would hide behind the Screencast choice. */}
                {stringValue(value.live_view) === 'webrtc' ||
                fieldError(errors, 'live_view_max_kbps') ? (
                  <NumberField
                    field="live_view_max_kbps"
                    label="Video bitrate cap (kbps)"
                    value={value.live_view_max_kbps}
                    placeholder={DEFAULTS.live_view_max_kbps}
                    min={500}
                    max={100_000}
                    hint="Most one video stream may use, 500-100000. The stream adapts below it to what the network carries."
                    error={fieldError(errors, 'live_view_max_kbps')}
                    onChange={(next) => setNumber('live_view_max_kbps', next)}
                  />
                ) : null}
                <NumberField
                  field="frame_density"
                  label="Frame density"
                  value={value.frame_density}
                  placeholder={DEFAULTS.frame_density}
                  min={1}
                  max={3}
                  step={0.5}
                  hint={FRAME_DENSITY_HINT}
                  error={fieldError(errors, 'frame_density')}
                  onChange={(next) => setNumber('frame_density', next, true)}
                />
                <NumberField
                  field="live_view_quality"
                  label="Screencast JPEG quality"
                  value={value.live_view_quality}
                  placeholder={DEFAULTS.live_view_quality}
                  min={1}
                  max={100}
                  hint="1 to 100. Lower blurs text first."
                  error={fieldError(errors, 'live_view_quality')}
                  onChange={(next) => setNumber('live_view_quality', next)}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="Screenshots"
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field="screenshot_quality"
                  label="JPEG quality"
                  value={value.screenshot_quality}
                  placeholder={DEFAULTS.screenshot_quality}
                  min={1}
                  max={100}
                  hint="1 to 100. Higher is sharper and larger."
                  error={fieldError(errors, 'screenshot_quality')}
                  onChange={(next) => setNumber('screenshot_quality', next)}
                />
              </SettingsList>
            </ConfigSection>
          </>
        ) : null}

        {selection === 'limits' ? (
          <>
            <ConfigSection
              title="Live history"
              description="Recent console and network events each tab keeps."
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field="console_buffer"
                  label="Console entries per session"
                  value={value.console_buffer}
                  placeholder={DEFAULTS.console_buffer}
                  hint={`${formatCount(numberValue(value.console_buffer, DEFAULTS.console_buffer))} entries retained.`}
                  error={fieldError(errors, 'console_buffer')}
                  onChange={(next) => setNumber('console_buffer', next)}
                />
                <NumberField
                  field="network_buffer"
                  label="Network entries per session"
                  value={value.network_buffer}
                  placeholder={DEFAULTS.network_buffer}
                  hint={`${formatCount(numberValue(value.network_buffer, DEFAULTS.network_buffer))} requests retained.`}
                  error={fieldError(errors, 'network_buffer')}
                  onChange={(next) => setNumber('network_buffer', next)}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="Page snapshots"
              description="Large pages are cut off after this many nodes."
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field="max_snapshot_nodes"
                  label="Maximum snapshot nodes"
                  value={value.max_snapshot_nodes}
                  placeholder={DEFAULTS.max_snapshot_nodes}
                  hint={`${formatCount(numberValue(value.max_snapshot_nodes, DEFAULTS.max_snapshot_nodes))} nodes maximum per snapshot.`}
                  error={fieldError(errors, 'max_snapshot_nodes')}
                  onChange={(next) => setNumber('max_snapshot_nodes', next)}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="PDF rendering"
              description="Limits for drawing one page from PDF bytes."
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field="render_pdf_max_bytes"
                  label="Maximum PDF size (bytes)"
                  value={value.render_pdf_max_bytes}
                  placeholder={DEFAULTS.render_pdf_max_bytes}
                  min={1}
                  hint={`Currently ${formatBytes(numberValue(value.render_pdf_max_bytes, DEFAULTS.render_pdf_max_bytes))}.`}
                  error={fieldError(errors, 'render_pdf_max_bytes')}
                  onChange={(next) => setNumber('render_pdf_max_bytes', next)}
                />
                <NumberField
                  field="render_pdf_max_concurrent"
                  label="Maximum concurrent renders"
                  value={value.render_pdf_max_concurrent}
                  placeholder={DEFAULTS.render_pdf_max_concurrent}
                  min={1}
                  hint="Each render holds a slot from decoding through cleanup."
                  error={fieldError(errors, 'render_pdf_max_concurrent')}
                  onChange={(next) => setNumber('render_pdf_max_concurrent', next)}
                />
                <NumberField
                  field="render_pdf_timeout_ms"
                  label="Render timeout (ms)"
                  value={value.render_pdf_timeout_ms}
                  placeholder={DEFAULTS.render_pdf_timeout_ms}
                  min={1}
                  hint="Includes queueing, browser startup, loading and capture."
                  error={fieldError(errors, 'render_pdf_timeout_ms')}
                  onChange={(next) => setNumber('render_pdf_timeout_ms', next)}
                />
              </SettingsList>
            </ConfigSection>
          </>
        ) : null}

        {selection === 'behavior' ? (
          <>
            <ConfigSection
              title="Timeouts"
              description="Calls can ask for less time, never more than the maximum."
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field="default_timeout_ms"
                  label="Default timeout (milliseconds)"
                  value={value.default_timeout_ms}
                  placeholder={DEFAULTS.default_timeout_ms}
                  hint={`Currently ${durationLabel(numberValue(value.default_timeout_ms, DEFAULTS.default_timeout_ms))}.`}
                  error={fieldError(errors, 'default_timeout_ms')}
                  onChange={(next) => setNumber('default_timeout_ms', next)}
                />
                <NumberField
                  field="max_timeout_ms"
                  label="Maximum timeout (milliseconds)"
                  value={value.max_timeout_ms}
                  placeholder={DEFAULTS.max_timeout_ms}
                  hint={`Currently ${durationLabel(numberValue(value.max_timeout_ms, DEFAULTS.max_timeout_ms))}.`}
                  error={fieldError(errors, 'max_timeout_ms')}
                  onChange={(next) => setNumber('max_timeout_ms', next)}
                />
                <NumberField
                  field="inactive_after_ms"
                  label="Sleep idle tabs after (milliseconds)"
                  value={value.inactive_after_ms}
                  placeholder={DEFAULTS.inactive_after_ms}
                  hint={`Currently ${durationLabel(numberValue(value.inactive_after_ms, DEFAULTS.inactive_after_ms))}. A tab nobody watches or calls for this long closes its page and keeps its place; selecting it loads the page again. Incognito tabs close instead. Set 0 to keep every page open.`}
                  error={fieldError(errors, 'inactive_after_ms')}
                  onChange={(next) => setNumber('inactive_after_ms', next)}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="Allowed links"
              description="Tabs can only open URLs with these schemes."
            >
              <SettingsList className="br-cfg-section-list">
                <CommaListField
                  field="allowed_schemes"
                  label="Allowed URL schemes"
                  hint="Comma-separated, without ://. Keep it short."
                  placeholder="http, https"
                  value={stringList(value.allowed_schemes, DEFAULTS.allowed_schemes)}
                  error={fieldError(errors, 'allowed_schemes')}
                  onChange={(schemes) => onChange({ ...value, allowed_schemes: schemes })}
                />
              </SettingsList>
            </ConfigSection>
          </>
        ) : null}

        {selection === 'access' ? (
          <>
            <ConfigSection
              title="Sensitive browser data"
            >
              <SettingsList className="br-cfg-section-list">
                <CheckField
                  field="allow_history_access"
                  label="Expose visited-page history"
                  hint="Lets callers list the pages a tab visited."
                  value={value.allow_history_access}
                  fallback={DEFAULTS.allow_history_access}
                  error={fieldError(errors, 'allow_history_access')}
                  onChange={(next) => setBoolean('allow_history_access', next)}
                />
                <CheckField
                  field="allow_cookie_import"
                  label="Allow cookie imports"
                  hint="Lets callers add cookies to a tab."
                  value={value.allow_cookie_import}
                  fallback={DEFAULTS.allow_cookie_import}
                  error={fieldError(errors, 'allow_cookie_import')}
                  onChange={(next) => setBoolean('allow_cookie_import', next)}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="Private tab proxies"
              description="An incognito tab opened with proxy uses one of these. Empty refuses every proxy."
            >
              <SettingsList className="br-cfg-section-list">
                <CommaListField
                  field="allowed_proxies"
                  label="Allowed proxies"
                  hint="Comma-separated scheme://host:port (http, https, socks4, socks5), no credentials. Callers can pick only these."
                  placeholder="socks5://127.0.0.1:1080"
                  value={stringList(value.allowed_proxies, DEFAULTS.allowed_proxies)}
                  error={fieldError(errors, 'allowed_proxies')}
                  onChange={(proxies) => onChange({ ...value, allowed_proxies: proxies })}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="Blocked hosts"
              description="No tab and no scraping call reaches these, whoever asks. Tabs follow a change when the browser next starts, and take no proxy from the system."
            >
              <SettingsList className="br-cfg-section-list">
                <CommaListField
                  field="blocked_hosts"
                  label="Blocked hosts"
                  hint="Comma-separated hosts, addresses or host:port, with * and ? as wildcards. *:3113 blocks a port under every name."
                  placeholder="*.internal.example, 10.*, *:3113"
                  value={stringList(value.blocked_hosts, DEFAULTS.blocked_hosts)}
                  error={fieldError(errors, 'blocked_hosts')}
                  onChange={(hosts) => onChange({ ...value, blocked_hosts: hosts })}
                />
                <CommaListField
                  field="allowed_hosts"
                  label="Exceptions"
                  hint="Hosts or host:port that stay reachable although the list covers them. No wildcards. Tabs with a proxy are refused beside them."
                  placeholder="auth.internal.example:443"
                  value={stringList(value.allowed_hosts, DEFAULTS.allowed_hosts)}
                  error={fieldError(errors, 'allowed_hosts')}
                  onChange={(hosts) => onChange({ ...value, allowed_hosts: hosts })}
                />
              </SettingsList>
            </ConfigSection>
            <ConfigSection
              title="Site permissions"
              description="Exact origins win over hostnames, then the fallback applies."
            >
              <DefaultOriginPolicy value={value} errors={errors} onChange={onChange} />
              <OriginPolicies value={value} errors={errors} onChange={onChange} />
            </ConfigSection>
          </>
        ) : null}

        {selection === 'scraping' ? (
          <div data-field="scrapling" tabIndex={-1}>
            <ConfigSection
              title="Runtime"
              description="Separate from your browser tabs, with its own Chromium."
            >
              <SettingsList className="br-cfg-section-list">
                <SelectField
                  field={['scrapling', 'security_mode']}
                  label="Security mode"
                  value={stringValue(asObject(value.scrapling).security_mode, DEFAULTS.scrapling.security_mode)}
                  options={[
                    {
                      value: 'safe',
                      label: 'Safe — storage has a limit',
                    },
                    {
                      value: 'compat',
                      label: 'Compat — no storage limit',
                    },
                  ]}
                  hint="Compat needs Linux on x86_64 or arm64."
                  error={fieldError(errors, ['scrapling', 'security_mode'])}
                  onChange={(next) => setNestedString('scrapling', 'security_mode', next)}
                />
                <TextField
                  field={['scrapling', 'chromium_executable']}
                  label="Scraping Chromium executable"
                  value={stringValue(asObject(value.scrapling).chromium_executable)}
                  placeholder="Auto-detect Chromium"
                  hint="Separate from your browser tabs' executable."
                  error={fieldError(errors, ['scrapling', 'chromium_executable'])}
                  onChange={(next) => setNestedString('scrapling', 'chromium_executable', next)}
                />
                <CheckField
                  field={['scrapling', 'allow_loopback']}
                  label="Allow loopback targets"
                  hint="Lets scraping reach localhost. Keep off on shared workers."
                  value={asObject(value.scrapling).allow_loopback}
                  fallback={DEFAULTS.scrapling.allow_loopback}
                  error={fieldError(errors, ['scrapling', 'allow_loopback'])}
                  onChange={(next) => setNestedBoolean('scrapling', 'allow_loopback', next)}
                />
              </SettingsList>
              {stringValue(asObject(value.scrapling).security_mode, DEFAULTS.scrapling.security_mode) === 'compat' ? (
                <StatusPanel
                  variant="warn"
                  headline="Compat mode"
                  detail="Storage has no limit in Compat mode."
                />
              ) : null}
            </ConfigSection>

            <ConfigSection
              title="Fetch defaults"
              description="Used when a call doesn't set its own."
            >
              <SettingsList className="br-cfg-section-list">
                <TextField
                  field={['scrapling', 'defaults', 'impersonate']}
                  label="Browser fingerprint"
                  value={stringValue(
                    asObject(asObject(value.scrapling).defaults).impersonate,
                    DEFAULTS.scrapling.defaults.impersonate,
                  )}
                  placeholder={DEFAULTS.scrapling.defaults.impersonate}
                  hint="For example chrome or firefox."
                  error={fieldError(errors, ['scrapling', 'defaults', 'impersonate'])}
                  onChange={(next) => setDeepString('scrapling', 'defaults', 'impersonate', next)}
                />
                <TextField
                  field={['scrapling', 'defaults', 'proxy']}
                  label="Proxy URL"
                  value={stringValue(asObject(asObject(value.scrapling).defaults).proxy)}
                  placeholder="Direct connection"
                  hint="Empty connects directly."
                  error={fieldError(errors, ['scrapling', 'defaults', 'proxy'])}
                  onChange={(next) => setDeepString('scrapling', 'defaults', 'proxy', next)}
                />
                <CheckField
                  field={['scrapling', 'defaults', 'headless']}
                  label="Run fetches headless"
                  hint="Fetches run without a visible window."
                  value={asObject(asObject(value.scrapling).defaults).headless}
                  fallback={DEFAULTS.scrapling.defaults.headless}
                  error={fieldError(errors, ['scrapling', 'defaults', 'headless'])}
                  onChange={(next) => setDeepBoolean('scrapling', 'defaults', 'headless', next)}
                />
                <CheckField
                  field={['scrapling', 'defaults', 'network_idle']}
                  label="Wait for network idle"
                  hint="Waits for late network requests before returning."
                  value={asObject(asObject(value.scrapling).defaults).network_idle}
                  fallback={DEFAULTS.scrapling.defaults.network_idle}
                  error={fieldError(errors, ['scrapling', 'defaults', 'network_idle'])}
                  onChange={(next) => setDeepBoolean('scrapling', 'defaults', 'network_idle', next)}
                />
                <CheckField
                  field={['scrapling', 'defaults', 'include_html']}
                  label="Include source HTML"
                  hint="Returns raw HTML with the extracted content."
                  value={asObject(asObject(value.scrapling).defaults).include_html}
                  fallback={DEFAULTS.scrapling.defaults.include_html}
                  error={fieldError(errors, ['scrapling', 'defaults', 'include_html'])}
                  onChange={(next) => setDeepBoolean('scrapling', 'defaults', 'include_html', next)}
                />
              </SettingsList>
            </ConfigSection>

            <ConfigSection
              title="Capacity and storage"
            >
              <SettingsList className="br-cfg-section-list">
                <NumberField
                  field={['scrapling', 'max_bulk_concurrency']}
                  label="Maximum bulk concurrency"
                  value={asObject(value.scrapling).max_bulk_concurrency}
                  placeholder={DEFAULTS.scrapling.max_bulk_concurrency}
                  hint="Requests at once in one bulk call."
                  error={fieldError(errors, ['scrapling', 'max_bulk_concurrency'])}
                  onChange={(next) => setNestedNumber('scrapling', 'max_bulk_concurrency', next)}
                />
                <NumberField
                  field={['scrapling', 'max_sessions']}
                  label="Maximum scraping sessions"
                  value={asObject(value.scrapling).max_sessions}
                  placeholder={DEFAULTS.scrapling.max_sessions}
                  hint="Separate from your browser tabs."
                  error={fieldError(errors, ['scrapling', 'max_sessions'])}
                  onChange={(next) => setNestedNumber('scrapling', 'max_sessions', next)}
                />
                <NumberField
                  field={['scrapling', 'session_idle_timeout_s']}
                  label="Session idle timeout (seconds)"
                  value={asObject(value.scrapling).session_idle_timeout_s}
                  placeholder={DEFAULTS.scrapling.session_idle_timeout_s}
                  hint="Applies after a restart."
                  error={fieldError(errors, ['scrapling', 'session_idle_timeout_s'])}
                  onChange={(next) => setNestedNumber('scrapling', 'session_idle_timeout_s', next)}
                />
                <NumberField
                  field={['scrapling', 'adaptive_max_bytes']}
                  label="Adaptive storage limit (bytes)"
                  value={asObject(value.scrapling).adaptive_max_bytes}
                  placeholder={DEFAULTS.scrapling.adaptive_max_bytes}
                  hint={`Currently ${formatBytes(numberValue(asObject(value.scrapling).adaptive_max_bytes, DEFAULTS.scrapling.adaptive_max_bytes))}. Ignored in compat mode.`}
                  error={fieldError(errors, ['scrapling', 'adaptive_max_bytes'])}
                  onChange={(next) => setNestedNumber('scrapling', 'adaptive_max_bytes', next)}
                />
                <TextField
                  field={['scrapling', 'adaptive_storage_path']}
                  label="Adaptive storage path"
                  value={stringValue(
                    asObject(value.scrapling).adaptive_storage_path,
                    DEFAULTS.scrapling.adaptive_storage_path,
                  )}
                  placeholder={DEFAULTS.scrapling.adaptive_storage_path}
                  hint="Relative to the project folder. Applies after a restart."
                  error={fieldError(errors, ['scrapling', 'adaptive_storage_path'])}
                  onChange={(next) => setNestedString('scrapling', 'adaptive_storage_path', next)}
                />
              </SettingsList>
            </ConfigSection>

            <ConfigSection
              title="Agent guidance"
            >
              <SettingsList className="br-cfg-section-list">
                <CheckField
                  field={['scrapling', 'inject_guidance']}
                  label="Teach agents to scrape"
                  hint="Adds scraping tips to agent prompts. Applies on save."
                  value={asObject(value.scrapling).inject_guidance}
                  fallback={DEFAULTS.scrapling.inject_guidance}
                  error={fieldError(errors, ['scrapling', 'inject_guidance'])}
                  onChange={(next) => setNestedBoolean('scrapling', 'inject_guidance', next)}
                />
              </SettingsList>
            </ConfigSection>
          </div>
        ) : null}
    </div>
  )
}

export function BrowserConfigForm(props: ConfigFormProps & { iii?: ExtensionIii }) {
  const value = browserConfigurationValue(props.value)
  const { ref: rootRef, narrow } = useContainerNarrow({ below: CONFIG_NARROW_BELOW })
  const [selection, setSelection] = useState<SectionId>('launch')
  const domRef = useRef<HTMLDivElement | null>(null)
  const focusFieldName = props.focusField?.join('.') ?? ''
  const focusRoot = props.focusField?.[0] ?? ''

  const setRoot = useCallback(
    (node: HTMLDivElement | null) => {
      rootRef(node)
      domRef.current = node
    },
    [rootRef],
  )

  useEffect(() => {
    if (!focusRoot) return
    setSelection(FIELD_SECTION[focusRoot] ?? 'launch')
  }, [focusRoot])

  useEffect(() => {
    if (!focusFieldName || !focusRoot || !domRef.current) return
    if (selection !== (FIELD_SECTION[focusRoot] ?? 'launch')) return
    const target =
      domRef.current.querySelector<HTMLElement>(`[data-field="${CSS.escape(focusFieldName)}"]`) ??
      domRef.current.querySelector<HTMLElement>(`[data-field="${CSS.escape(focusRoot)}"]`)
    target?.focus()
    target?.scrollIntoView({ block: 'center' })
  }, [focusFieldName, focusRoot, selection])

  const sections = configSections(value)

  return (
    <div className={`br-cfg${narrow ? ' narrow' : ''}`} ref={setRoot}>
      <Tabs
        value={selection}
        onValueChange={(next) => setSelection(next as SectionId)}
        className="br-cfg-tabs"
      >
        <TabsList aria-label="Browser settings" className="br-cfg-tablist">
          {sections.map((section) => {
            const Icon = SECTION_ICONS[section.id]
            return (
              <TabsTrigger
                key={section.id}
                value={section.id}
                icon={<Icon aria-hidden />}
                title={section.summary}
                data-config-section={section.id}
              >
                {section.label}
              </TabsTrigger>
            )
          })}
        </TabsList>
        {sections.map((section) => (
          <TabsContent key={section.id} value={section.id} className="br-cfg-panel">
            {section.id === selection ? (
              <BrowserConfigEditor
                selection={section.id}
                value={value}
                errors={props.errors}
                iii={props.iii}
                onChange={(nextValue) => props.onChange(migrateBrowserConfiguration(props.value, nextValue))}
              />
            ) : null}
          </TabsContent>
        ))}
      </Tabs>

      {props.errors && props.errors.size > 0 ? (
        <StatusPanel
          variant="alert"
          headline="Fix the marked fields"
          detail={`${props.errors.size} ${props.errors.size === 1 ? 'field needs' : 'fields need'} a change.`}
          className="br-cfg-status"
        />
      ) : null}
    </div>
  )
}
