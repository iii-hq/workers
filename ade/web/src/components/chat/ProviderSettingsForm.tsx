import { ChevronRight, SlidersHorizontal } from '@iii-workers/icons'
import { type ReactNode, useId, useState } from 'react'
import { SecretKeyField } from '@/components/secrets/SecretKeyField'
import { Switch } from '@/components/shadcn/switch'
import { Textarea } from '@/components/shadcn/textarea'
import { Input } from '@/components/ui/Input'
import { Pressable } from '@/components/ui/Pressable'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { KEY_PROVIDERS } from '@/lib/onboarding/catalog'
import { cn } from '@/lib/utils'
import type {
  JsonSchema,
  JsonValue,
} from '@/pages/Configuration/tabs/WorkersTab/api'
import { LocalServer, type LocalServerStatus } from './LocalServer'
import { ProviderSignIn } from './ProviderSignIn'

type JsonObject = { [key: string]: JsonValue }

interface ProviderSettingsFormProps {
  providerId: string
  schema: JsonSchema
  value: JsonValue
  onChange: (next: JsonValue) => void
  errors?: ReadonlyMap<string, string>
  credentialEnvVar?: string
  configured?: boolean
  /** What the router reports about the credential it resolved. */
  credentialStatus?: {
    source?: string
    error?: string
    checking?: boolean
    detail?: string
  }
  /**
   * Apply a key change at once (`secret://NAME` or `env://NAME`, or
   * `undefined` to clear it)
   * instead of leaving it in the draft for Save — what the model picker does,
   * so storing a key connects the provider in one step.
   */
  onCredentialChange?: (next: string | undefined) => Promise<unknown>
  /** A model server on this machine: whether it answers, not a sign-in. */
  localServer?: LocalServerStatus & { name: string; onCheck: () => void }
  className?: string
}

/** Provider keys are read by the router, nobody else. */
const ROUTER_CONSUMERS = ['llm-router'] as const

function asObject(value: JsonValue): JsonObject {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? value
    : {}
}

function schemaProperties(schema: JsonSchema): Record<string, JsonSchema> {
  const properties = schema.properties
  return properties &&
    typeof properties === 'object' &&
    !Array.isArray(properties)
    ? (properties as Record<string, JsonSchema>)
    : {}
}

function stringValue(value: JsonValue | undefined): string {
  return typeof value === 'string' ? value : ''
}

function fieldError(
  errors: ReadonlyMap<string, string> | undefined,
  field: string,
): string | undefined {
  return errors?.get(`/${field}`) ?? errors?.get(field)
}

function FieldMessage({ message }: { message?: string }) {
  return message ? (
    <p className="text-body text-alert" role="alert">
      {message}
    </p>
  ) : null
}

/** The schema's own words for a field, when it has any. */
function fieldDescription(schema: JsonSchema | undefined): string | undefined {
  return typeof schema?.description === 'string' && schema.description.trim()
    ? schema.description.trim()
    : undefined
}

/** One field: its label, the schema's description, the control, its error. */
function Field({
  id,
  label,
  description,
  error,
  children,
}: {
  id: string
  label: string
  description?: string
  error?: string
  children: ReactNode
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-medium text-ink">
        {label}
      </label>
      {description ? (
        <p id={`${id}-about`} className="text-body text-pretty text-ink-faint">
          {description}
        </p>
      ) : null}
      {children}
      <FieldMessage message={error} />
    </div>
  )
}

/** One part of a provider's page, ruled off from the next. */
const SECTION = 'px-4 py-5 @lg:px-6'

/**
 * Friendly fallback for the router's common provider settings. An API-key
 * provider's key goes through the secrets worker like everywhere else in the
 * console (`SecretKeyField`): encrypted, or kept in this project's `.env`
 * when the user prefers an environment variable, so the router slice only
 * ever holds `secret://NAME` or `env://NAME`; a provider that signs in on its
 * own shows that sign-in. What few people change (the output cap, the system
 * prompt) folds under Advanced, open when any of it is set.
 */
export function ProviderSettingsForm({
  providerId,
  schema,
  value,
  onChange,
  errors,
  credentialEnvVar,
  configured,
  credentialStatus,
  onCredentialChange,
  localServer,
  className,
}: ProviderSettingsFormProps) {
  const headingId = useId()
  const advancedId = useId()
  const apiUrlId = useId()
  const maxTokensId = useId()
  const promptId = useId()
  const current = asObject(value)
  const properties = schemaProperties(schema)
  const systemPromptSchema = properties.system_prompt
  const hasSystemPrompt = typeof current.system_prompt === 'string'
  const systemPromptDefault =
    typeof systemPromptSchema?.default === 'string'
      ? systemPromptSchema.default
      : ''
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const [unfolded, setUnfolded] = useState(
    () => !phone || current.max_tokens !== undefined || hasSystemPrompt,
  )
  // A field that stops the save is never folded away.
  const advanced =
    unfolded ||
    Boolean(
      fieldError(errors, 'max_tokens') ?? fieldError(errors, 'system_prompt'),
    )

  function patch(field: string, next: JsonValue | undefined) {
    const updated = { ...current }
    if (next === undefined) delete updated[field]
    else updated[field] = next
    onChange(updated)
  }

  const keyField = credentialEnvVar ? (
    <SecretKeyField
      frame="section"
      label={localServer ? 'API key (optional)' : undefined}
      name={credentialEnvVar}
      value={stringValue(current.api_key) || undefined}
      onChange={(next) =>
        onCredentialChange ? onCredentialChange(next) : patch('api_key', next)
      }
      consumers={ROUTER_CONSUMERS}
      environment
      // Without a key a local server is not short of anything.
      status={
        localServer ? undefined : { ...credentialStatus, connected: configured }
      }
      keysUrl={
        KEY_PROVIDERS.find((entry) => entry.providerId === providerId)?.keysUrl
      }
    />
  ) : null

  return (
    <div
      className={cn(
        'divide-y divide-edge font-inter text-sm text-ink',
        className,
      )}
    >
      <div className={SECTION}>
        {localServer ? (
          <LocalServer
            name={localServer.name}
            status={localServer}
            onCheck={localServer.onCheck}
          />
        ) : (
          (keyField ?? <ProviderSignIn providerId={providerId} />)
        )}
      </div>

      {properties.api_url || properties.max_tokens || systemPromptSchema ? (
        <section
          aria-labelledby={headingId}
          className={cn(SECTION, 'flex flex-col gap-4')}
        >
          <div className="flex items-center gap-2.5">
            <SlidersHorizontal
              className="size-4.5 shrink-0 text-ink-faint"
              aria-hidden
            />
            <h3
              id={headingId}
              className={cn('font-semibold', phone ? 'text-base' : 'text-sm')}
            >
              Provider settings
            </h3>
          </div>

          {properties.api_url ? (
            <Field
              id={apiUrlId}
              label="API endpoint"
              description={
                fieldDescription(properties.api_url) ??
                'Where requests for this provider are sent.'
              }
              error={fieldError(errors, 'api_url')}
            >
              <Input
                id={apiUrlId}
                aria-describedby={`${apiUrlId}-about`}
                value={stringValue(current.api_url)}
                onChange={(next) => patch('api_url', next || undefined)}
                placeholder={
                  typeof properties.api_url.default === 'string'
                    ? properties.api_url.default
                    : 'Use provider default'
                }
                inputMode="url"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
              />
            </Field>
          ) : null}

          {properties.max_tokens || systemPromptSchema ? (
            <div>
              <Pressable
                aria-expanded={advanced}
                aria-controls={advanced ? advancedId : undefined}
                onClick={() => setUnfolded(!advanced)}
                className="flex h-9 items-center gap-2 rounded-md text-sm font-medium text-ink pointer-coarse:h-11"
              >
                <ChevronRight
                  aria-hidden
                  className={cn(
                    'size-4 text-ink-faint transition-transform duration-(--motion-duration-control)',
                    advanced && 'rotate-90',
                  )}
                />
                Advanced
              </Pressable>
              {advanced ? (
                <div id={advancedId} className="flex flex-col gap-4 pt-2">
                  {properties.max_tokens ? (
                    <Field
                      id={maxTokensId}
                      label="Maximum output tokens"
                      description={
                        fieldDescription(properties.max_tokens) ??
                        'The most tokens one reply may contain.'
                      }
                      error={fieldError(errors, 'max_tokens')}
                    >
                      <Input
                        id={maxTokensId}
                        aria-describedby={`${maxTokensId}-about`}
                        value={
                          typeof current.max_tokens === 'number'
                            ? String(current.max_tokens)
                            : ''
                        }
                        onChange={(next) => {
                          const parsed = Number(next)
                          patch(
                            'max_tokens',
                            next === '' || Number.isNaN(parsed)
                              ? undefined
                              : parsed,
                          )
                        }}
                        placeholder={
                          typeof properties.max_tokens.default === 'number'
                            ? String(properties.max_tokens.default)
                            : 'Use provider default'
                        }
                        inputMode="numeric"
                        className="@md:max-w-50"
                      />
                    </Field>
                  ) : null}

                  {systemPromptSchema ? (
                    <div className="flex flex-col gap-2.5">
                      <label
                        htmlFor={promptId}
                        className="flex cursor-pointer items-center justify-between gap-4 pointer-coarse:min-h-11"
                      >
                        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <span className="text-sm font-medium">
                            Custom system prompt
                          </span>
                          <span className="text-body text-pretty text-ink-faint">
                            Leave off to use the prompt supplied by the
                            provider.
                          </span>
                        </span>
                        <Switch
                          id={promptId}
                          checked={hasSystemPrompt}
                          onCheckedChange={(on) =>
                            patch(
                              'system_prompt',
                              on ? systemPromptDefault : undefined,
                            )
                          }
                        />
                      </label>
                      {hasSystemPrompt ? (
                        <Textarea
                          aria-label="Custom system prompt"
                          value={stringValue(current.system_prompt)}
                          onChange={(event) =>
                            patch('system_prompt', event.currentTarget.value)
                          }
                          rows={6}
                          placeholder="Enter a provider-specific system prompt"
                          className="max-h-80 min-h-32"
                        />
                      ) : null}
                      <FieldMessage
                        message={fieldError(errors, 'system_prompt')}
                      />
                    </div>
                  ) : null}
                </div>
              ) : null}
            </div>
          ) : null}
          <FieldMessage message={errors?.get('')} />
        </section>
      ) : errors?.get('') ? (
        <div className={SECTION}>
          <FieldMessage message={errors.get('')} />
        </div>
      ) : null}

      {/* A server on this machine asks for a key only when started with one. */}
      {localServer && keyField ? (
        <div className={SECTION}>{keyField}</div>
      ) : null}
    </div>
  )
}
