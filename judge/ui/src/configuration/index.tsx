import {
  Button,
  type ConfigFormProps,
  type ExtensionIii,
  SettingsSection,
  StatusPanel,
  Switch,
  uiClasses,
} from '@iii-dev/console-ui'
import { Check, RefreshCw } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { JudgeMark, judgeName } from '../session/judges'

/** What the hub uses when the entry stores no provider. */
export const BUILT_IN_PROVIDER = 'typesafe'
const PROVIDER_FUNCTION = /^judge-([a-z0-9-]{1,64})::(evaluate|configuration-id|status)$/

export interface RegisteredProvider {
  provider: string
  worker: string
  namespace: string
  /** It answers `judge-<provider>::status` (a hosted judge saying whether it holds a key). */
  status: boolean
}
interface FunctionsList {
  functions?: { function_id: string; namespace?: string; worker_name?: string }[]
}
type Engine = Pick<ExtensionIii, 'call'>

/** Every `judge-<provider>` worker, one row per provider (by its `evaluate` or
 * its configuration id). A local provider loads its model on first use. */
export async function listProviders(iii: Engine): Promise<RegisteredProvider[]> {
  // Providers register their functions as internal (callers use the hub), so
  // they only show up when internal registrations are included.
  const reply = await iii.call<FunctionsList>(
    'engine::functions::list',
    { include_internal: true },
    { timeoutMs: 10_000 },
  )
  const seen = new Map<string, RegisteredProvider>()
  for (const fn of reply?.functions ?? []) {
    const match = PROVIDER_FUNCTION.exec(fn.function_id)
    if (!match) continue
    const [, provider, surface] = match
    const entry = seen.get(provider) ?? { provider, worker: fn.worker_name ?? `judge-${provider}`, namespace: fn.namespace ?? '', status: false }
    if (surface === 'status') entry.status = true
    seen.set(provider, entry)
  }
  return [...seen.values()].sort((a, b) => a.provider.localeCompare(b.provider))
}

/** Bind the form to the console's engine client once, at registration. */
export function createJudgeConfigForm(iii: Engine) {
  return function JudgeConfigForm(props: ConfigFormProps) {
    return <JudgeRoutingForm {...props} iii={iii} />
  }
}

/** The decision models the form lists: every registered one, plus a stored one that is not. */
interface JudgeChoice {
  provider: string
  /** `judge-<provider>`, with the namespace when the engine names one. */
  where: string
  registered: boolean
}

export function JudgeRoutingForm({ iii, ...props }: ConfigFormProps & { iii: Engine }) {
  const rootRef = useRef<HTMLDivElement>(null)
  // null = the first listing has not answered yet.
  const [providers, setProviders] = useState<RegisteredProvider[] | null>(null)
  const [listError, setListError] = useState<string | null>(null)
  // Judges that run but cannot answer (a hosted one with no key), by provider.
  const [keyless, setKeyless] = useState<ReadonlySet<string>>(() => new Set())
  // A listing is in flight: the Refresh glyph turns until it answers.
  const [listing, setListing] = useState(false)
  const refresh = useCallback(() => {
    setListError(null)
    setListing(true)
    listProviders(iii)
      .then((list) => {
        setProviders(list)
        // Only a hosted judge answers `status`; asking it costs no call to its API.
        void Promise.all(
          list
            .filter((entry) => entry.status)
            .map((entry) =>
              iii
                .call<{ configured?: unknown }>(`judge-${entry.provider}::status`, {}, { timeoutMs: 5_000 })
                .then((answer) => (answer?.configured === false ? [entry.provider] : []))
                .catch(() => []),
            ),
        ).then((found) => setKeyless(new Set(found.flat())))
      })
      .catch((error: unknown) => {
        setListError(error instanceof Error ? error.message : String(error))
        setProviders((current) => current ?? [])
      })
      .finally(() => setListing(false))
  }, [iii])
  useEffect(() => {
    refresh()
  }, [refresh])

  const focusField = props.focusField?.[0]
  useEffect(() => {
    if (focusField !== 'provider') return
    const field = rootRef.current?.querySelector<HTMLElement>('#judge-cfg-provider')
    field?.scrollIntoView?.({ block: 'center' })
    field?.focus()
  }, [focusField])

  if (props.value !== null && (typeof props.value !== 'object' || Array.isArray(props.value))) {
    return (
      <StatusPanel
        variant="info"
        headline="Decision model configuration is supplied as a single value"
        detail="Edit this value in the configuration source. It is preserved until you replace it with an object."
      />
    )
  }
  const value = props.value ?? {}
  const stored = typeof value.provider === 'string' ? value.provider : undefined
  const effective = stored ?? BUILT_IN_PROVIDER
  const registered = providers?.find((entry) => entry.provider === effective)
  const preloadAll = value.preload_all === true
  const setPreloadAll = (on: boolean) => {
    const draft = { ...value }
    if (on) draft.preload_all = true
    else delete draft.preload_all
    props.onChange(draft)
  }
  const setProvider = (next: string | undefined) => {
    const draft = { ...value }
    if (next === undefined) delete draft.provider
    else draft.provider = next
    props.onChange(draft)
  }

  const choices: JudgeChoice[] = (providers ?? []).map((entry) => ({
    provider: entry.provider,
    where: [entry.worker, entry.namespace].filter(Boolean).join(' · '),
    registered: true,
  }))
  if (stored && !choices.some((choice) => choice.provider === stored)) {
    choices.push({ provider: stored, where: `${judgeName(stored)} is not running`, registered: false })
  }
  const providerError = props.errors?.get('/provider')
  const unassociatedErrors = [...(props.errors?.entries() ?? [])].filter(
    ([pointer]) => pointer !== '/provider' && pointer !== '/preload_all',
  )

  return (
    <div className="judge-ui-form" ref={rootRef}>
      <SettingsSection
        title="Default decision model"
        description="Answers when a chat or a call names no decision model of its own. A change applies to the next call."
        // The list's own action sits with its title, not as a row among the
        // judges it lists.
        action={
          <button
            type="button"
            className="judge-ui-form-refresh"
            onClick={refresh}
            disabled={listing}
            aria-label="Refresh the list of running decision models"
          >
            <RefreshCw size={16} aria-hidden className={listing ? uiClasses.spin : undefined} />
            Refresh
          </button>
        }
      >
        {/* The choice, as the chat's picker shows it: each judge with its
            mark and where it runs; the default carries the check. Keys and
            models live on the judge itself. */}
        <div
          id="judge-cfg-provider"
          data-field="provider"
          className="judge-ui-form-judges"
          role="group"
          aria-label="Default decision model"
          aria-busy={providers === null || undefined}
          aria-invalid={providerError ? true : undefined}
          aria-describedby={providerError ? 'judge-cfg-provider-error' : undefined}
          // Focusable for the deep link; the rows take the keyboard from here.
          tabIndex={-1}
        >
          {choices
            // A judge that cannot answer (the hub's built-in Jev with no key)
            // is no choice for the default; listed only while it is the one.
            .filter((choice) => choice.provider === effective || !keyless.has(choice.provider))
            .map((choice) => {
            const selected = choice.provider === effective
            return (
              <button
                key={choice.provider}
                type="button"
                className="judge-ui-form-judge"
                data-judge-choice={choice.provider}
                aria-pressed={selected}
                onClick={() => setProvider(choice.provider === BUILT_IN_PROVIDER && stored === undefined ? undefined : choice.provider)}
              >
                <JudgeMark provider={choice.provider} />
                <span className="judge-ui-form-judge-copy">
                  <span className="judge-ui-form-judge-label">{judgeName(choice.provider)}</span>
                  <span className="judge-ui-form-judge-description">
                    {[
                      choice.provider === BUILT_IN_PROVIDER && stored === undefined ? 'Built-in default' : undefined,
                      // Default or not, it says when it cannot answer: no key yet.
                      keyless.has(choice.provider) ? 'Needs an API key' : undefined,
                      choice.where,
                    ]
                      .filter(Boolean)
                      .join(' · ')}
                  </span>
                </span>
                <span className="judge-ui-form-judge-check" aria-hidden="true">
                  {selected ? <Check size={16} aria-hidden /> : null}
                </span>
              </button>
            )
          })}
          {providers === null ? (
            <p className="judge-ui-form-empty" role="status">
              Checking which decision models are running
            </p>
          ) : choices.length === 0 ? (
            <p className="judge-ui-form-empty">No decision model is running. Add one from the chat’s decision model picker.</p>
          ) : null}
        </div>
        {providerError ? (
          <p id="judge-cfg-provider-error" className="judge-ui-form-empty" role="alert">
            {providerError}
          </p>
        ) : null}
      </SettingsSection>
      <SettingsSection
        title="Memory"
        description="A local decision model loads its model on first use and keeps it while it is the default; the others unload after ten idle minutes."
      >
        {/* One row, as the chat picker's switch: what it does beside the
            switch, never a control stranded under a paragraph. */}
        <label className="judge-ui-form-switch" data-field="preload_all">
          <span className="judge-ui-form-switch-copy">
            <span className="judge-ui-form-judge-label">Keep every local decision model loaded</span>
            <span className="judge-ui-form-switch-description">
              No request waits for a load. Each decision model holds its memory: about 6 GB for Decider, SemIf or Clef, 1.3 GB
              for Laya.
            </span>
          </span>
          <Switch
            id="judge-cfg-preload_all"
            checked={preloadAll}
            aria-label="Keep every local decision model loaded"
            onChange={(event) => setPreloadAll(event.currentTarget.checked)}
          />
        </label>
        {props.errors?.get('/preload_all') ? (
          <p className="judge-ui-form-empty" role="alert">
            {props.errors.get('/preload_all')}
          </p>
        ) : null}
      </SettingsSection>
      {listError ? (
        <StatusPanel
          variant="warn"
          headline="Could not list decision model providers"
          detail={`${listError}. The stored value stays selectable; retry once the engine answers.`}
          action={
            <Button type="button" variant="ghost" size="sm" onClick={refresh}>
              Retry
            </Button>
          }
        />
      ) : providers && !registered ? (
        <StatusPanel
          variant="warn"
          headline={`${judgeName(effective)} is not running`}
          detail="Calls answer provider_unavailable until that worker registers. Start it, then refresh, or pick a registered provider."
        />
      ) : null}
      {unassociatedErrors.length > 0 ? (
        <StatusPanel
          variant="alert"
          headline="Review the configuration errors"
          detail={unassociatedErrors.map(([pointer, message]) => (
            <div key={pointer}>
              {pointer ? `${pointer}: ` : ''}
              {message}
            </div>
          ))}
        />
      ) : null}
    </div>
  )
}
