import { RefreshCw } from '@iii-workers/icons'
import {
  type FocusEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/ui/Button'
import { Skeleton } from '@/components/ui/Skeleton'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { CLAUDE_CODE_PROVIDER } from '@/lib/backend/claude-accounts'
import { resolveConfigurationFamily } from '@/lib/configuration-family'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { fetchProviderList, type ProviderListEntry } from '@/lib/models-catalog'
import { checkProviderKey, type ProviderKeyCheck } from '@/lib/onboarding/api'
import { useExtProviderConfigForm } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import { isObjectSchema } from '@/pages/Configuration/lib/schema/guard'
import { type Path, pathToPointer } from '@/pages/Configuration/lib/schema/path'
import { validateConfig } from '@/pages/Configuration/lib/schema/validate'
import {
  getConfiguration,
  isValueChanged,
  type JsonSchema,
  type JsonValue,
  MAX_SAVE_ATTEMPTS,
  type SetResponse,
} from '@/pages/Configuration/tabs/WorkersTab/api'
import { ConflictNotice } from '@/pages/Configuration/tabs/WorkersTab/ConflictNotice'
import { isDirty } from '@/pages/Configuration/tabs/WorkersTab/dirty'
import { parseSetError } from '@/pages/Configuration/tabs/WorkersTab/errors'
import {
  useConfigurationSchema,
  useConfigurationsList,
  useConfigurationValue,
  useReadForSave,
  useSetConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/hooks'
import {
  mergeDraft,
  openConflicts,
  takeStored,
} from '@/pages/Configuration/tabs/WorkersTab/merge'
import {
  describeReplaced,
  replacedValue,
  takeInReplaced,
} from '@/pages/Configuration/tabs/WorkersTab/replaced'
import {
  SaveBar,
  type SaveStatus,
} from '@/pages/Configuration/tabs/WorkersTab/SaveBar'
import { ClaudeCodeAccountsSection } from './ClaudeAccountsDialog'
import { providerForModel } from './model-picker-presentation'
import { ProviderSettingsForm } from './ProviderSettingsForm'
import { ClaudeCodeSkipPermissionsSection } from './SkipPermissionsSwitch'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

const ROUTER_CONFIGURATION_FAMILY = 'llm-router'

type JsonObject = { [key: string]: JsonValue }

type ProviderSliceResult =
  | { kind: 'ready'; value: JsonValue }
  | { kind: 'invalid'; message: string }

/**
 * Return the provider slice that a form may edit without coercing an opaque
 * root or sibling block. A null root/provider is the engine's unconfigured
 * value and starts as an empty object only in the local draft; no write is
 * performed until the operator explicitly saves.
 */
export function providerSliceFromValue(
  value: JsonValue | undefined,
  providerId: string,
): ProviderSliceResult {
  if (value === undefined) {
    return { kind: 'invalid', message: 'configuration value is still loading' }
  }
  if (value === null) return { kind: 'ready', value: {} }
  if (!isJsonObject(value)) {
    return {
      kind: 'invalid',
      message: 'the router configuration value is not an editable object',
    }
  }

  const providers = value.providers
  if (providers === undefined) return { kind: 'ready', value: {} }
  if (providers === null || !isJsonObject(providers)) {
    return {
      kind: 'invalid',
      message: 'the router providers block is not an editable object',
    }
  }

  const providerValue = providers[providerId]
  return providerValue === undefined || providerValue === null
    ? { kind: 'ready', value: {} }
    : { kind: 'ready', value: providerValue }
}

/**
 * Merge one provider draft into the complete raw router value. Unknown root
 * fields, sibling providers, credentials and `${ENV:default}` strings remain
 * untouched. Returning null refuses to overwrite an incompatible raw shape.
 */
export function mergeProviderConfigurationValue(
  value: JsonValue | undefined,
  providerId: string,
  providerValue: JsonValue,
): JsonValue | null {
  if (value === null) {
    return { providers: { [providerId]: providerValue } }
  }
  if (!isJsonObject(value)) return null

  const providers = value.providers
  if (providers === undefined) {
    return { ...value, providers: { [providerId]: providerValue } }
  }
  if (!isJsonObject(providers)) return null

  return {
    ...value,
    providers: { ...providers, [providerId]: providerValue },
  }
}

type KeyCheckState =
  | { phase: 'idle' }
  | { phase: 'checking' }
  | { phase: 'done'; result: ProviderKeyCheck }

export interface CredentialStatus {
  connected?: boolean
  source?: string
  error?: string
  checking?: boolean
  detail?: string
}

/**
 * What the key field shows: the router's view, corrected by what the
 * provider actually listed. A resolved key with no models is a key the
 * upstream refused, not a connection.
 */
export function credentialStatusFor(
  provider: ProviderListEntry | undefined,
  check: KeyCheckState,
  modelCount: number,
): CredentialStatus {
  const listing = provider?.supports_model_listing !== false
  const models =
    check.phase === 'done'
      ? Math.max(check.result.models, modelCount)
      : modelCount
  const configured =
    check.phase === 'done' ? check.result.configured : provider?.configured
  const refused = Boolean(configured) && listing && models === 0
  const error =
    provider?.credential_error ??
    (check.phase === 'done' ? check.result.error : undefined) ??
    (refused && check.phase !== 'checking'
      ? 'The provider lists no models with this key. Check that it is valid and has API access.'
      : undefined)
  return {
    connected: Boolean(configured) && !refused,
    source: provider?.credential_source,
    error,
    checking: check.phase === 'checking',
    detail:
      models > 0 ? `${models} ${models === 1 ? 'model' : 'models'}` : undefined,
  }
}

/** The provider slice with `api_key` set to `next`, or without it. */
export function withApiKey(
  slice: JsonValue,
  next: string | undefined,
): JsonValue {
  const copy: JsonObject = isJsonObject(slice) ? { ...slice } : {}
  if (next === undefined) delete copy.api_key
  else copy.api_key = next
  return copy
}

function isJsonObject(value: unknown): value is JsonObject {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function nestedObject(value: unknown, key: string): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return {}
  const next = (value as Record<string, unknown>)[key]
  return next && typeof next === 'object' && !Array.isArray(next)
    ? (next as Record<string, unknown>)
    : {}
}

function providerSchemaOf(
  schema: JsonSchema | null,
  providerId: string,
): JsonSchema | null {
  const properties = nestedObject(schema, 'properties')
  const providers = nestedObject(properties.providers, 'properties')
  const provider = providers[providerId]
  return isObjectSchema(provider) ? provider : null
}

function errorText(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message) return error.message
  if (typeof error === 'string' && error) return error
  return fallback
}

function retryButton(onRetry: () => void) {
  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      onClick={onRetry}
      className="shrink-0"
    >
      <RefreshCw className="size-4" aria-hidden />
      Retry
    </Button>
  )
}

function loadErrorPanel(headline: string, detail: string, onRetry: () => void) {
  return (
    <StatusPanel
      role="alert"
      variant="alert"
      headline={headline}
      detail={detail}
      action={retryButton(onRetry)}
    />
  )
}

function resolutionMessage(
  resolution: ReturnType<typeof resolveConfigurationFamily>,
): string {
  if (resolution.kind === 'ambiguous') {
    return `Multiple router configurations match this provider form: ${resolution.ids.join(', ')}. Open Settings → Workers to choose or remove the duplicate router configuration, then retry.`
  }
  return 'No live router configuration advertises this provider form. Start or configure the router, then retry.'
}

function relativeProviderPointer(
  pointer: string | undefined,
  providerId: string,
): string {
  if (!pointer) return ''
  const escapedProviderId = providerId.replace(/~/g, '~0').replace(/\//g, '~1')
  const prefix = `/providers/${escapedProviderId}`
  if (pointer === prefix) return ''
  if (pointer.startsWith(`${prefix}/`)) return pointer.slice(prefix.length)
  return ''
}

interface ProviderConfigurationPanelProps {
  providerId: string
  onDirtyChange?: (dirty: boolean) => void
  className?: string
}

/**
 * Focused editor for one provider slice inside the authoritative router
 * configuration. The host resolves the live router id from the registry,
 * then keeps validation/save lifecycle and raw-value merging authoritative.
 */
export function ProviderConfigurationPanel({
  providerId,
  onDirtyChange,
  className,
}: ProviderConfigurationPanelProps) {
  const ctx = useConversationsCtxOptional()
  const providerFormOverride = useExtProviderConfigForm(providerId)
  const [keyCheck, setKeyCheck] = useState<KeyCheckState>({ phase: 'idle' })
  const [freshProvider, setFreshProvider] = useState<ProviderListEntry | null>(
    null,
  )
  const keyCheckRun = useRef(0)
  // Another provider is another check.
  // biome-ignore lint/correctness/useExhaustiveDependencies: resets on purpose when the provider changes
  useEffect(() => {
    keyCheckRun.current += 1
    // Bail-out updates: on mount nothing changes, so nothing re-renders.
    setKeyCheck((current) =>
      current.phase === 'idle' ? current : { phase: 'idle' },
    )
    setFreshProvider((current) => (current === null ? current : null))
  }, [providerId])
  const provider = ctx?.presentProviders.find(
    (entry) => entry.id === providerId,
  )
  const modelCount =
    ctx?.modelOptions.filter(
      (option) => providerForModel(option.id) === providerId,
    ).length ?? 0

  // Resolution is a prerequisite, not a fallback. No schema/value request is
  // enabled until this exact live id is known.
  const configurationsQuery = useConfigurationsList()
  const resolution = useMemo(
    () =>
      configurationsQuery.data
        ? resolveConfigurationFamily(
            ROUTER_CONFIGURATION_FAMILY,
            configurationsQuery.data,
          )
        : null,
    [configurationsQuery.data],
  )
  const effectiveConfigurationId =
    resolution?.kind === 'resolved' ? resolution.id : null
  const schemaQuery = useConfigurationSchema(effectiveConfigurationId)
  const valueQuery = useConfigurationValue(effectiveConfigurationId)
  const setMutation = useSetConfiguration(effectiveConfigurationId)
  const readForSave = useReadForSave()
  // Its own: a key can be stored while the form saves.
  const keyMutation = useSetConfiguration(effectiveConfigurationId)

  const editorIdentity = effectiveConfigurationId
    ? `${effectiveConfigurationId}\u0000${providerId}`
    : null
  const identityRef = useRef<string | null>(editorIdentity)
  const generationRef = useRef(0)
  const seededIdentityRef = useRef<string | null>(null)
  const hydratedDataUpdatedAtRef = useRef<number | null>(null)
  const draftsByIdentityRef = useRef(
    new Map<
      string,
      { draft: JsonValue; baseline: JsonValue; conflicts: Path[] }
    >(),
  )
  const pendingRestoreRef = useRef<{
    identity: string
    draft: JsonValue
    baseline: JsonValue
    conflicts: Path[]
  } | null>(null)
  const activeEditorIdentityRef = useRef<string | null>(editorIdentity)
  const dataUpdatedAtRef = useRef(valueQuery.dataUpdatedAt)
  dataUpdatedAtRef.current = valueQuery.dataUpdatedAt
  const [draft, setDraft] = useState<JsonValue | undefined>(undefined)
  const [baseline, setBaseline] = useState<JsonValue | undefined>(undefined)
  const [status, setStatus] = useState<SaveStatus>({ kind: 'idle' })
  // What storing a key alone replaced. A save of the form has its own word
  // first: this one waits for it.
  const [keyWarning, setKeyWarning] = useState<SaveStatus>()
  const [serverErrors, setServerErrors] = useState<Map<string, string>>(
    new Map(),
  )
  // Settings changed here and elsewhere, found when Save reads them again.
  const [conflicts, setConflicts] = useState<Path[]>([])
  const draftRef = useRef<JsonValue | undefined>(draft)
  draftRef.current = draft
  const baselineRef = useRef<JsonValue | undefined>(baseline)
  baselineRef.current = baseline
  const conflictsRef = useRef(conflicts)
  conflictsRef.current = conflicts

  const providerValue = useMemo(
    () => providerSliceFromValue(valueQuery.data, providerId),
    [valueQuery.data, providerId],
  )

  // A configuration/provider switch is a new editor, even when React keeps
  // the panel mounted for the picker page transition. Dirty drafts are kept
  // only under their complete identity; a destination never inherits another
  // configuration/provider's draft or secrets.
  useEffect(() => {
    generationRef.current += 1
    const previousIdentity = activeEditorIdentityRef.current
    // Gone again before the entry was read: the draft stays parked.
    const waiting = pendingRestoreRef.current
    if (waiting) draftsByIdentityRef.current.set(waiting.identity, waiting)
    if (
      previousIdentity !== null &&
      previousIdentity !== editorIdentity &&
      draftRef.current !== undefined &&
      baselineRef.current !== undefined &&
      isDirty(baselineRef.current, draftRef.current)
    ) {
      draftsByIdentityRef.current.set(previousIdentity, {
        draft: draftRef.current,
        baseline: baselineRef.current,
        conflicts: conflictsRef.current,
      })
    }

    activeEditorIdentityRef.current = editorIdentity
    identityRef.current = editorIdentity
    seededIdentityRef.current = null
    hydratedDataUpdatedAtRef.current = null
    const preserved = editorIdentity
      ? draftsByIdentityRef.current.get(editorIdentity)
      : undefined
    if (preserved && editorIdentity) {
      // Consume the parked entry immediately. It is restored only after the
      // current server value has been read, and on top of that one.
      draftsByIdentityRef.current.delete(editorIdentity)
      pendingRestoreRef.current = { ...preserved, identity: editorIdentity }
    } else {
      pendingRestoreRef.current = null
    }
    setDraft(undefined)
    setBaseline(undefined)
    setConflicts([])
    setServerErrors(new Map())
    setStatus({ kind: 'idle' })
    setKeyWarning(undefined)
  }, [editorIdentity])

  const hydrated =
    editorIdentity !== null && seededIdentityRef.current === editorIdentity
  const dirty =
    hydrated &&
    baseline !== undefined &&
    draft !== undefined &&
    isDirty(baseline, draft)

  // Hydrate once per identity. A background refetch updates a clean editor,
  // but never overwrites a dirty draft. A parked draft goes on top of what is
  // stored now, as in a save.
  useEffect(() => {
    if (
      editorIdentity === null ||
      effectiveConfigurationId === null ||
      valueQuery.data === undefined ||
      (pendingRestoreRef.current !== null && valueQuery.isFetching) ||
      providerValue.kind !== 'ready'
    ) {
      return
    }
    if (seededIdentityRef.current !== editorIdentity) {
      seededIdentityRef.current = editorIdentity
      hydratedDataUpdatedAtRef.current = dataUpdatedAtRef.current
      const pendingRestore = pendingRestoreRef.current
      pendingRestoreRef.current = null
      setBaseline(providerValue.value)
      if (pendingRestore?.identity === editorIdentity) {
        const merged = mergeDraft(
          pendingRestore.baseline,
          pendingRestore.draft,
          providerValue.value,
        )
        setDraft(merged.value)
        setConflicts(
          openConflicts(
            pendingRestore.conflicts,
            merged.conflicts,
            merged.value,
            providerValue.value,
          ),
        )
      } else {
        setDraft(providerValue.value)
      }
      setServerErrors(new Map())
      return
    }
    if (
      !dirty &&
      hydratedDataUpdatedAtRef.current !== valueQuery.dataUpdatedAt
    ) {
      hydratedDataUpdatedAtRef.current = dataUpdatedAtRef.current
      setBaseline(providerValue.value)
      setDraft(providerValue.value)
    }
  }, [
    dirty,
    editorIdentity,
    effectiveConfigurationId,
    providerValue,
    valueQuery.data,
    valueQuery.dataUpdatedAt,
    valueQuery.isFetching,
  ])

  // Nothing unsaved any more: a word about unsaved changes is over for good.
  useEffect(() => {
    if (dirty) return
    setStatus((cur) =>
      cur.kind === 'warning' && cur.onlyWhileDirty ? { kind: 'idle' } : cur,
    )
  }, [dirty])

  useEffect(() => {
    onDirtyChange?.(dirty)
  }, [dirty, onDirtyChange])
  useEffect(
    () => () => {
      onDirtyChange?.(false)
    },
    [onDirtyChange],
  )
  // Closed: a save that is refused now is not tried again.
  useEffect(
    () => () => {
      generationRef.current += 1
    },
    [],
  )

  const providerSchema = useMemo(
    () => providerSchemaOf(schemaQuery.data?.schema ?? null, providerId),
    [schemaQuery.data?.schema, providerId],
  )
  const clientErrors = useMemo(
    () =>
      draft === undefined || !providerSchema
        ? new Map<string, string>()
        : validateConfig(draft, providerSchema),
    [draft, providerSchema],
  )
  const errors = useMemo(() => {
    const merged = new Map(serverErrors)
    for (const [pointer, message] of clientErrors) merged.set(pointer, message)
    return merged
  }, [clientErrors, serverErrors])

  const handleChange = useCallback((next: JsonValue) => {
    setDraft(next)
    setServerErrors(new Map())
    setStatus((current) =>
      current.kind === 'error' || current.kind === 'saved'
        ? { kind: 'idle' }
        : current,
    )
  }, [])

  const handleReset = useCallback(() => {
    if (!hydrated) return
    if (editorIdentity) draftsByIdentityRef.current.delete(editorIdentity)
    pendingRestoreRef.current = null
    setDraft(baseline)
    setConflicts([])
    setServerErrors(new Map())
    setStatus({ kind: 'idle' })
    setKeyWarning(undefined)
  }, [baseline, hydrated, editorIdentity])

  // An edit in the form can settle a conflict too.
  const unresolved = useMemo(
    () =>
      draft === undefined || baseline === undefined
        ? []
        : openConflicts(conflicts, [], draft, baseline),
    [baseline, conflicts, draft],
  )
  // For good only once the field is left: `95` passes `9` on the way.
  const settleTyped = useCallback((event: FocusEvent) => {
    // Another window came to the front; the field keeps the keyboard.
    if (event.target === document.activeElement) return
    const mine = draftRef.current
    const stored = baselineRef.current
    if (mine === undefined || stored === undefined) return
    setConflicts((open) =>
      open.length === 0 ? open : openConflicts(open, [], mine, stored),
    )
  }, [])
  const settle = useCallback((path: Path) => {
    const pointer = pathToPointer(path)
    setConflicts((open) =>
      open.filter((other) => pathToPointer(other) !== pointer),
    )
  }, [])
  const handleTakeStored = useCallback(
    (path: Path) => {
      if (draft === undefined || baseline === undefined) return
      handleChange(takeStored(draft, baseline, path))
      settle(path)
    },
    [baseline, draft, handleChange, settle],
  )

  const schemaMatchesId = schemaQuery.data?.id === effectiveConfigurationId
  const schemaMissing = schemaMatchesId && schemaQuery.data?.schema === null
  const canSave =
    resolution?.kind === 'resolved' &&
    !configurationsQuery.error &&
    !schemaQuery.error &&
    !valueQuery.error &&
    schemaMatchesId &&
    !schemaMissing &&
    hydrated &&
    dirty &&
    draft !== undefined &&
    valueQuery.data !== undefined &&
    clientErrors.size === 0 &&
    unresolved.length === 0 &&
    status.kind !== 'saving'

  const save = async () => {
    if (
      !canSave ||
      editorIdentity === null ||
      effectiveConfigurationId === null
    ) {
      return
    }
    const saveIdentity = editorIdentity
    const saveId = effectiveConfigurationId
    const saveGeneration = generationRef.current
    const left = () =>
      identityRef.current !== saveIdentity ||
      generationRef.current !== saveGeneration
    setStatus({ kind: 'saving' })
    // Read by now, unless a word about the form stood in its place.
    if (status.kind === 'idle' || status.kind === 'saved') {
      setKeyWarning(undefined)
    }
    setServerErrors(new Map())
    try {
      let read: JsonValue
      let written: JsonValue
      let response: SetResponse
      for (let attempt = 1; ; attempt++) {
        // The router's entry holds every provider, and a write replaces all
        // of it: read it again, so that only what was edited here changes.
        const current = await readForSave(saveId)
        if (
          left() ||
          baselineRef.current === undefined ||
          draftRef.current === undefined
        )
          return
        const slice = providerSliceFromValue(current, providerId)
        if (slice.kind !== 'ready') throw new Error(slice.message)
        const merged = mergeDraft(
          baselineRef.current,
          draftRef.current,
          slice.value,
        )
        setBaseline(slice.value)
        setDraft(merged.value)
        if (merged.conflicts.length > 0) {
          setConflicts(merged.conflicts)
          setStatus({ kind: 'idle' })
          return
        }
        if (
          providerSchema &&
          validateConfig(merged.value, providerSchema).size > 0
        ) {
          throw new Error(
            'these settings do not fit together any more, check the marked ones',
          )
        }
        const whole = mergeProviderConfigurationValue(
          current,
          providerId,
          merged.value,
        )
        if (whole === null) {
          throw new Error(
            'The raw router value cannot safely preserve its shape.',
          )
        }
        read = current
        written = merged.value
        try {
          response = await setMutation.mutateAsync({
            id: saveId,
            value: whole,
            expected: current,
          })
          break
        } catch (error) {
          // Somebody saved between the read and the write: merge with that.
          if (left() || attempt >= MAX_SAVE_ATTEMPTS || !isValueChanged(error))
            throw error
        }
      }
      if (left()) return
      const saved = providerSliceFromValue(response.new_value, providerId)
      if (saved.kind !== 'ready') {
        setStatus({ kind: 'error', message: saved.message })
        return
      }
      draftsByIdentityRef.current.delete(saveIdentity)
      pendingRestoreRef.current = null
      setBaseline(saved.value)
      setConflicts([])
      // Edited while the save ran, or not.
      const typed = draftRef.current
      const edited = isDirty(written, typed)
      if (!edited) setDraft(saved.value)
      // This engine saved over somebody: what they changed for this provider
      // goes into the form, and the operator is told about all of it.
      let warning: SaveStatus | undefined
      const replaced = replacedValue(response, read)
      if (replaced !== undefined) {
        const before = providerSliceFromValue(read, providerId)
        const theirs = providerSliceFromValue(replaced, providerId)
        let form = edited && typed !== undefined ? typed : saved.value
        if (before.kind === 'ready' && theirs.kind === 'ready') {
          form = takeInReplaced(before.value, saved.value, theirs.value, form)
          setDraft(form)
        }
        // A block that is missing on one side counts as an empty one, so that
        // its settings are named one by one.
        const entry = (value: JsonValue, slice: ProviderSliceResult) =>
          slice.kind === 'ready'
            ? (mergeProviderConfigurationValue(
                value,
                providerId,
                slice.value,
              ) ?? value)
            : value
        warning = describeReplaced({
          read: entry(read, before),
          written: response.new_value,
          replaced: entry(replaced, theirs),
          form: entry(response.new_value, { kind: 'ready', value: form }),
          schema: schemaQuery.data?.schema ?? null,
        })
      }
      if (warning) setStatus(warning)
      else if (edited) setStatus({ kind: 'idle' })
      else setStatus({ kind: 'saved', savedAtMs: Date.now() })
      void ctx?.refreshModels()
    } catch (error) {
      if (left()) return
      const parsed = parseSetError(error)
      setStatus({ kind: 'error', message: parsed.message })
      setServerErrors(
        new Map([
          [relativeProviderPointer(parsed.pointer, providerId), parsed.message],
        ]),
      )
    }
  }

  // A key change from the credential field lands at once, alone: read the
  // authoritative value, change only this provider's `api_key`, write it, and
  // mirror the change into the baseline and the draft — other unsaved edits
  // in the form are neither written nor lost.
  const applyCredential = useCallback(
    async (next: string | undefined) => {
      if (effectiveConfigurationId === null) {
        throw new Error('The router configuration is not resolved yet.')
      }
      const identity = identityRef.current
      let read: JsonValue
      let response: SetResponse
      for (let attempt = 1; ; attempt++) {
        const current = await getConfiguration(effectiveConfigurationId, {
          raw: true,
        })
        const slice = providerSliceFromValue(current, providerId)
        if (slice.kind !== 'ready') throw new Error(slice.message)
        const merged = mergeProviderConfigurationValue(
          current,
          providerId,
          withApiKey(slice.value, next),
        )
        if (merged === null) {
          throw new Error(
            'The raw router value cannot safely preserve its shape.',
          )
        }
        try {
          read = current
          response = await keyMutation.mutateAsync({
            id: effectiveConfigurationId,
            value: merged,
            expected: current,
          })
          break
        } catch (error) {
          if (attempt >= MAX_SAVE_ATTEMPTS || !isValueChanged(error)) {
            throw error
          }
        }
      }
      // Stored for the provider it was typed for; another one may show by now.
      if (identityRef.current !== identity) return
      setBaseline((value) =>
        value === undefined ? value : withApiKey(value, next),
      )
      setDraft((value) =>
        value === undefined ? value : withApiKey(value, next),
      )
      const replaced = replacedValue(response, read)
      setKeyWarning(
        replaced === undefined
          ? undefined
          : describeReplaced({
              read,
              written: response.new_value,
              replaced,
              form: response.new_value,
              schema: schemaQuery.data?.schema ?? null,
            }),
      )
      // Then, in the background, what the wizard does after a key: wait for
      // the router to resolve it and ask the provider for its models — a key
      // the upstream refuses lists none.
      const run = ++keyCheckRun.current
      setKeyCheck(next ? { phase: 'checking' } : { phase: 'idle' })
      void (async () => {
        const result = next ? await checkProviderKey(providerId) : null
        const providers = await fetchProviderList().catch(() => null)
        if (keyCheckRun.current !== run) return
        setFreshProvider(
          providers?.find((entry) => entry.id === providerId) ?? null,
        )
        if (result) setKeyCheck({ phase: 'done', result })
        if (result && result.models > 0) void ctx?.refreshModels()
      })()
    },
    [
      ctx,
      effectiveConfigurationId,
      keyMutation,
      providerId,
      schemaQuery.data?.schema,
    ],
  )

  const shownProvider = freshProvider ?? provider
  const credentialStatus = credentialStatusFor(
    shownProvider,
    keyCheck,
    modelCount,
  )

  const retryResolution = useCallback(() => {
    void configurationsQuery.refetch()
  }, [configurationsQuery.refetch])
  const retryReads = useCallback(() => {
    // Retry is read-only. The next resolved identity must hydrate from its own
    // schema/value; never copy this editor's draft, baseline, or secrets into it.
    void configurationsQuery.refetch()
    void schemaQuery.refetch()
    void valueQuery.refetch()
  }, [configurationsQuery.refetch, schemaQuery.refetch, valueQuery.refetch])

  const loading =
    schemaQuery.isLoading ||
    valueQuery.isLoading ||
    !schemaMatchesId ||
    valueQuery.data === undefined ||
    (providerValue.kind === 'ready' && !hydrated)
  const loadError = schemaQuery.error ?? valueQuery.error

  return (
    <section
      aria-label="Provider configuration"
      className={cn(
        'configuration-surface flex min-h-0 flex-1 flex-col',
        className,
      )}
      onBlur={settleTyped}
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-5 pb-5 font-inter">
        {providerId === CLAUDE_CODE_PROVIDER ? (
          <>
            <ClaudeCodeAccountsSection />
            {/* claude-code-skip-permissions §5: the global switch beside
                the accounts, shown on D8 alone (not the accounts gate). */}
            <ClaudeCodeSkipPermissionsSection />
          </>
        ) : null}
        {configurationsQuery.error ? (
          loadErrorPanel(
            'Could not resolve router configuration',
            errorText(
              configurationsQuery.error,
              'The configuration registry could not be read.',
            ),
            retryResolution,
          )
        ) : configurationsQuery.isLoading || !resolution ? (
          <div
            className="space-y-4 py-2"
            role="status"
            aria-label="Loading provider configuration"
          >
            <Skeleton className="h-5 w-36" />
            <Skeleton className="h-10 w-full" />
            <Skeleton className="h-10 w-full" />
          </div>
        ) : resolution.kind !== 'resolved' ? (
          loadErrorPanel(
            'Router configuration unavailable',
            resolutionMessage(resolution),
            retryResolution,
          )
        ) : loadError ? (
          loadErrorPanel(
            'Could not load provider configuration',
            errorText(
              loadError,
              'The router schema or value could not be read.',
            ),
            retryReads,
          )
        ) : loading ? (
          <div
            className="space-y-4 py-2"
            role="status"
            aria-label="Loading provider configuration"
          >
            <Skeleton className="h-5 w-36" />
            <Skeleton className="h-10 w-full" />
            <Skeleton className="h-10 w-full" />
          </div>
        ) : schemaMissing ? (
          <StatusPanel
            role="alert"
            variant="alert"
            headline="Provider configuration schema unavailable"
            detail="The router registered this configuration without a JSON schema. No fields or defaults were materialized."
            action={retryButton(retryReads)}
          />
        ) : providerValue.kind === 'invalid' ? (
          <StatusPanel
            role="alert"
            variant="alert"
            headline="Provider configuration is not editable"
            detail={providerValue.message}
          />
        ) : draft !== undefined && providerFormOverride ? (
          <providerFormOverride.component
            providerId={providerId}
            schema={providerSchema}
            value={draft}
            onChange={handleChange}
            errors={errors}
            configured={provider?.configured}
            available={provider?.available}
            modelCount={modelCount}
          />
        ) : draft !== undefined && providerSchema && isJsonObject(draft) ? (
          <ProviderSettingsForm
            providerId={providerId}
            schema={providerSchema}
            value={draft}
            onChange={handleChange}
            errors={errors}
            credentialEnvVar={shownProvider?.credential_env_var}
            configured={credentialStatus.connected}
            credentialStatus={credentialStatus}
            onCredentialChange={applyCredential}
          />
        ) : (
          <div className="rounded-xl bg-surface px-5 py-4 text-sm leading-relaxed text-ink-faint ring-1 ring-inset ring-edge">
            {draft !== undefined && !isJsonObject(draft)
              ? 'This provider value is opaque; its provider-owned form must handle the value explicitly.'
              : 'This provider does not expose editable configuration.'}
          </div>
        )}
      </div>
      <SaveBar
        dirty={dirty}
        status={
          status.kind === 'idle' || status.kind === 'saved'
            ? (keyWarning ?? status)
            : status
        }
        onSave={() => void save()}
        onReset={handleReset}
        saveDisabled={!canSave}
      >
        {draft !== undefined && baseline !== undefined ? (
          <ConflictNotice
            conflicts={unresolved}
            draft={draft}
            stored={baseline}
            schema={providerSchema}
            disabled={status.kind === 'saving'}
            onKeepMine={settle}
            onTakeStored={handleTakeStored}
          />
        ) : null}
      </SaveBar>
    </section>
  )
}
