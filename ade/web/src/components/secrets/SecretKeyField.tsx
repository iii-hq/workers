import { formatRelative } from '@iii-dev/console-ui/format'
import {
  ExternalLink,
  KeyRound,
  LoaderCircle,
  Lock,
  Play,
  SquarePen,
  Trash2,
} from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useState } from 'react'
import { type ConnectionState, SignInHead } from '@/components/chat/SignInHead'
import { Button } from '@/components/shadcn/button'
import { Skeleton } from '@/components/ui/Skeleton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { addWorkersWithProgress, readableError } from '@/lib/onboarding/api'
import {
  defaultKeyInput,
  detectKeys,
  engineVarName,
  envFileName,
  envRefName,
  getSecret,
  getSecretsStatus,
  type KeyDetection,
  type KeyInput,
  type KeyStore,
  keyInputReady,
  keyReference,
  keyStore,
  preferredSource,
  SECRETS_WORKER,
  type SecretMeta,
  secretRef,
  secretRefName,
  storeKey,
} from '@/lib/secrets'
import { cn } from '@/lib/utils'
import { KeyChoice, KeyDestination } from './KeyChoice'

/** What the worker that uses the key reports about it, when it reports. */
export interface SecretKeyStatus {
  /** The consumer resolved a credential. */
  connected?: boolean
  /** `config | env | secret | none`, as llm-router reports it. */
  source?: string
  /** Why the reference did not resolve, in the consumer's words. */
  error?: string
  /** The consumer is still checking the key it was just given. */
  checking?: boolean
  /** What the key unlocked, shown beside the status (`11 models`). */
  detail?: string
}

export interface SecretKeyFieldProps {
  /** Secret name — also the environment variable the key is looked up under. */
  name: string
  /**
   * The field's configuration value: `secret://NAME`, `env://NAME`,
   * `${VAR}`, a literal, or empty.
   */
  value: string | undefined
  /**
   * Write the field: a `secret://` or `env://` reference, or `undefined` to
   * clear it. May return a promise; the field shows its failure.
   */
  onChange: (next: string | undefined) => unknown
  /** Workers allowed to read the key (`llm-router` for provider keys). */
  consumers: readonly string[]
  label?: string
  status?: SecretKeyStatus
  /** Where to create a key. */
  keysUrl?: string
  /**
   * The consumer also resolves `env://NAME` (llm-router does): offer keeping
   * the key as an environment variable in the secrets worker's env file
   * (`.env` unless its configuration names another).
   */
  environment?: boolean
  /**
   * `card` (the default) stands on its own in a worker's settings; `section`
   * is flush, for a page that rules its own sections.
   */
  frame?: 'card' | 'section'
  disabled?: boolean
  className?: string
}

type Busy = 'store' | 'remove' | 'install' | null

function updatedLabel(at: string): string {
  const relative = formatRelative(at)
  return relative === 'just now'
    ? 'updated just now'
    : `updated ${relative} ago`
}

/** `secrets::get`'s `location` for the env store, in words. */
function envLocationLabel(location: string | null | undefined): string {
  return location && /[\\/]/.test(location)
    ? `this project's ${envFileName(location)}`
    : "the secrets worker's environment"
}

/**
 * One credential, kept by the secrets worker: encrypted, with only
 * `secret://NAME` in configuration, or — where the consumer reads them — as
 * an environment variable in the secrets worker's env file, with `env://NAME`. It
 * shows what is in use and offers the same choices as the setup wizard:
 * reuse a key found on this machine, keep the stored one, or paste a new
 * one; plus moving a plain-text key into the store, replacing it, and
 * removing the reference. The secrets worker comes with llm-router; if it is
 * not running, the field offers to start it again.
 */
export function SecretKeyField({
  name,
  value,
  onChange,
  consumers,
  label = 'API key',
  status,
  keysUrl,
  environment,
  frame = 'card',
  disabled,
  className,
}: SecretKeyFieldProps) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const size = phone ? 'touch' : 'lg'
  const refName = secretRefName(value)
  const envName = envRefName(value)
  const engineVar = engineVarName(value)
  const literal = Boolean(value?.trim()) && !refName && !envName && !engineVar
  const referenced = refName ?? envName
  const currentStore: KeyStore = envName ? 'env' : 'vault'
  const storedName = referenced ?? name
  const stores: readonly KeyStore[] = environment ? ['vault', 'env'] : ['vault']

  // undefined: still loading · null: nothing kept under that name
  const [meta, setMeta] = useState<SecretMeta | null | undefined>(undefined)
  // undefined: still loading · false: the secrets worker is not running
  const [secretsUp, setSecretsUp] = useState<boolean | undefined>(undefined)
  const [detection, setDetection] = useState<KeyDetection | null>(null)
  const [envFile, setEnvFile] = useState<string>(envFileName(null))
  const [editing, setEditing] = useState(false)
  const [input, setInput] = useState<KeyInput | undefined>(undefined)
  const [busy, setBusy] = useState<Busy>(null)
  const [note, setNote] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [reload, setReload] = useState(0)

  // biome-ignore lint/correctness/useExhaustiveDependencies: `reload` re-reads the store after this field changed it
  useEffect(() => {
    let cancelled = false
    setMeta(undefined)
    void (async () => {
      try {
        const [current, found, status] = await Promise.all([
          getSecret(storedName, currentStore),
          detectKeys([name]),
          environment ? getSecretsStatus().catch(() => undefined) : undefined,
        ])
        if (cancelled) return
        setSecretsUp(current !== undefined)
        setMeta(current ?? null)
        setDetection(found?.[0] ?? null)
        setEnvFile(envFileName(status?.env_file))
      } catch (cause) {
        if (cancelled) return
        setSecretsUp(true)
        setMeta(null)
        setError(readableError(cause))
      }
    })()
    return () => {
      cancelled = true
    }
  }, [name, storedName, currentStore, environment, reload])

  const choose = useCallback(() => {
    setEditing(true)
    setError(null)
    setInput(
      defaultKeyInput(detection, envName && environment ? 'env' : 'vault'),
    )
  }, [detection, envName, environment])

  const store = async (next: KeyInput) => {
    setBusy('store')
    setError(null)
    try {
      await storeKey(
        name,
        next,
        consumers,
        `${label} for ${consumers.join(', ')}, stored from the ADE`,
      )
      await onChange(keyReference(name, next))
      setEditing(false)
      setInput(undefined)
      setReload((count) => count + 1)
    } catch (cause) {
      setError(readableError(cause))
    } finally {
      setBusy(null)
    }
  }

  const remove = async () => {
    setBusy('remove')
    setError(null)
    try {
      await onChange(undefined)
    } catch (cause) {
      setError(readableError(cause))
    } finally {
      setBusy(null)
    }
  }

  const install = async () => {
    setBusy('install')
    setError(null)
    try {
      await addWorkersWithProgress([SECRETS_WORKER], ({ note: line }) =>
        setNote(line ?? null),
      )
      setNote(null)
      setReload((count) => count + 1)
    } catch (cause) {
      setError(readableError(cause))
      setNote(null)
    } finally {
      setBusy(null)
    }
  }

  // With no key yet there is nothing to report on: the empty field says it.
  const hasKey = Boolean(value?.trim()) || Boolean(referenced)
  const refused = status?.error && !status.checking && hasKey
  const locked = disabled || busy !== null
  const spinner = (
    <LoaderCircle
      className="iii-ui-spin"
      data-icon="inline-start"
      aria-hidden
    />
  )

  const createKey = keysUrl ? (
    <a
      href={keysUrl}
      target="_blank"
      rel="noreferrer"
      className="inline-flex items-center gap-1.5 rounded-sm text-sm font-medium text-ink hover:underline focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50 pointer-coarse:min-h-11"
    >
      Create an API key
      <ExternalLink className="size-4 text-ink-faint" aria-hidden />
    </a>
  ) : null
  const cancel =
    editing && hasKey ? (
      <Button
        size={size}
        variant="ghost"
        onClick={() => setEditing(false)}
        disabled={locked}
      >
        Cancel
      </Button>
    ) : null

  /** What is in use, and the two things to do with it. */
  const inUse = (about: ReactNode) => (
    <div className="flex flex-col gap-3 @md:flex-row @md:items-center">
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span data-keep-mono className="truncate font-mono text-sm text-ink">
          {value?.trim()}
        </span>
        <span className="text-body wrap-anywhere text-ink-faint">{about}</span>
        {refused ? (
          <p className="mt-1.5 text-body text-pretty wrap-anywhere text-attention">
            {status.error}
          </p>
        ) : null}
      </div>
      <div className="grid shrink-0 grid-cols-2 gap-2 @md:self-start">
        <Button
          size={size}
          variant="secondary"
          onClick={choose}
          disabled={locked}
        >
          <SquarePen aria-hidden data-icon="inline-start" />
          Replace
        </Button>
        <Button
          size={size}
          variant="destructive"
          onClick={() => void remove()}
          disabled={locked}
        >
          {busy === 'remove' ? (
            spinner
          ) : (
            <Trash2 aria-hidden data-icon="inline-start" />
          )}
          {busy === 'remove' ? 'Removing…' : 'Remove'}
        </Button>
      </div>
    </div>
  )

  let body: ReactNode
  if (secretsUp === undefined) {
    body = <Skeleton className="h-9 w-full" />
  } else if (!secretsUp) {
    body = (
      <div className="flex flex-col gap-2">
        <p className="text-body text-ink-faint">
          The <span className="font-mono">secrets</span> worker, which keeps API
          keys for llm-router, is not running.
        </p>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size={size}
            variant="secondary"
            onClick={() => void install()}
            disabled={locked}
          >
            {busy === 'install' ? (
              spinner
            ) : (
              <Play aria-hidden data-icon="inline-start" />
            )}
            {busy === 'install'
              ? 'Starting the secrets worker…'
              : 'Start the secrets worker'}
          </Button>
          <span className="font-mono text-xs text-ink-faint">
            compose::add {SECRETS_WORKER}
          </span>
        </div>
        {note ? (
          <p role="status" className="text-body text-ink-faint">
            {note}
          </p>
        ) : null}
      </div>
    )
  } else if (editing || (!value?.trim() && !referenced)) {
    const pending = input ?? defaultKeyInput(detection)
    // Nothing to choose between (no key found on this machine, one store):
    // the field is the paste box with Save beside it, and one line under.
    const simple =
      stores.length === 1 &&
      !detection?.stored &&
      !preferredSource(detection) &&
      pending.mode === 'paste'
    const inUseFromEnv =
      !value?.trim() && status?.source === 'env' ? (
        <p className="text-body text-ink-faint">
          In use now: <span className="font-mono">{name}</span> from the
          worker's environment. Choose where to keep it to manage it here.
        </p>
      ) : null
    body = simple ? (
      <div className="flex flex-col gap-2">
        {inUseFromEnv}
        <div className="flex items-start gap-2">
          <KeyChoice
            name={name}
            detection={detection}
            value={pending}
            onChange={setInput}
            disabled={locked}
            stores={stores}
            envFile={envFile}
            className="min-w-0 flex-1"
          />
          {cancel}
          <Button
            size={size}
            onClick={() => void store(pending)}
            disabled={locked || !keyInputReady(pending)}
          >
            {busy === 'store' ? spinner : null}
            {busy === 'store' ? 'Saving…' : 'Save key'}
          </Button>
        </div>
        <p className="text-body text-ink-faint">
          Encrypted on this machine; configuration only gets{' '}
          <span className="font-mono text-ink">{secretRef(name)}</span>.
        </p>
        {createKey}
      </div>
    ) : (
      <div className="flex flex-col gap-2">
        {inUseFromEnv}
        <KeyChoice
          name={name}
          detection={detection}
          value={pending}
          onChange={setInput}
          disabled={locked}
          stores={stores}
          envFile={envFile}
        />
        <KeyDestination name={name} input={pending} envFile={envFile} />
        <div className="flex flex-wrap items-center gap-2 pt-1">
          {createKey}
          <div className="ml-auto flex items-center gap-2">
            {cancel}
            <Button
              size={size}
              onClick={() => void store(pending)}
              disabled={locked || !keyInputReady(pending)}
            >
              {busy === 'store' ? spinner : null}
              {busy === 'store'
                ? 'Saving…'
                : pending.mode === 'env'
                  ? 'Use variable'
                  : keyStore(pending) === 'env'
                    ? `Save to ${envFile}`
                    : 'Save key'}
            </Button>
          </div>
        </div>
      </div>
    )
  } else if (refName) {
    body = inUse(
      meta === undefined
        ? 'Reading the secrets store…'
        : meta
          ? [
              'Encrypted',
              meta.hint,
              meta.updated_at ? updatedLabel(meta.updated_at) : null,
            ]
              .filter(Boolean)
              .join(' · ')
          : 'Not in the secrets store',
    )
  } else if (envName) {
    body = inUse(
      meta === undefined
        ? 'Reading the secrets worker…'
        : meta === null
          ? `Not shared with ${consumers.join(', ')} yet`
          : meta.hint
            ? `Environment variable · ${meta.hint} · from ${envLocationLabel(meta.location)}`
            : `Not set in this project's ${envFile} or the secrets worker's environment`,
    )
  } else {
    // A plain-text key or an engine variable: what it is, and the move.
    body = (
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
        <span className="min-w-0 text-body text-ink-faint">
          {literal ? (
            <>
              Saved as plain text in configuration, which is meant to be
              committed.
            </>
          ) : (
            <>
              Expanded by the engine from its{' '}
              <span className="font-mono text-ink">{engineVar}</span> variable.
            </>
          )}
        </span>
        <Button
          size={size}
          variant="secondary"
          onClick={() =>
            literal && value
              ? void store({ mode: 'paste', value: value.trim() })
              : choose()
          }
          disabled={locked}
        >
          {busy === 'store' ? (
            spinner
          ) : (
            <Lock aria-hidden data-icon="inline-start" />
          )}
          {busy === 'store'
            ? 'Moving…'
            : literal
              ? 'Move to secrets store'
              : 'Choose where to keep it'}
        </Button>
      </div>
    )
  }

  return (
    <section
      aria-label={label}
      className={cn(
        '@container flex flex-col gap-3 font-inter text-sm text-ink',
        frame === 'card' &&
          'overflow-hidden rounded-xl bg-surface p-4 ring-1 ring-inset ring-edge',
        className,
      )}
    >
      <SignInHead
        icon={KeyRound}
        title={label}
        state={
          status && (hasKey || status.checking) ? keyState(status) : undefined
        }
      />
      {body}
      {refused && !referenced ? (
        <p className="text-body text-pretty wrap-anywhere text-attention">
          {status.error}
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-body wrap-anywhere text-alert">
          {error}
        </p>
      ) : null}
    </section>
  )
}

/** Beside the key's name: whether it works. */
function keyState(status: SecretKeyStatus): ConnectionState {
  if (status.checking) return { kind: 'busy', label: 'Checking…' }
  if (status.error) return { kind: 'needed', label: 'Needs attention' }
  return status.connected
    ? {
        kind: 'ok',
        label: ['Connected', status.detail].filter(Boolean).join(' · '),
      }
    : { kind: 'off', label: 'Not connected' }
}
