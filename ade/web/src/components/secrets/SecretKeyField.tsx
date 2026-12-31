import { formatRelative } from '@iii-dev/console-ui/format'
import {
  Check,
  CircleAlert,
  ExternalLink,
  KeyRound,
  LoaderCircle,
  Lock,
  Play,
  SquarePen,
  Trash2,
  X,
} from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Chip } from '@/components/ui/Chip'
import { Skeleton } from '@/components/ui/Skeleton'
import { addWorkersWithProgress, readableError } from '@/lib/onboarding/api'
import {
  defaultKeyInput,
  detectKeys,
  engineVarName,
  envFileName,
  envRefName,
  getSecret,
  getSecretsStatus,
  type HandedOut,
  handedOutSecrets,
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

/** Set when a worker read this key once because a person chose it on a card. */
function handedOutLabel(went: HandedOut | undefined): string | null {
  if (!went) return null
  const relative = formatRelative(went.at)
  return `given to ${went.worker} once, ${
    relative === 'just now' ? relative : `${relative} ago`
  }`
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
  disabled,
  className,
}: SecretKeyFieldProps) {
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
  const [went, setWent] = useState<HandedOut | undefined>(undefined)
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
    setWent(undefined)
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
        const all = current ? await handedOutSecrets().catch(() => []) : []
        if (!cancelled) setWent(all.find(({ ref }) => ref === current?.ref))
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
  const tone = status?.checking
    ? 'neutral'
    : status?.error
      ? 'warning'
      : status?.connected
        ? 'success'
        : 'neutral'
  const chip = status?.checking
    ? 'Checking…'
    : status?.error
      ? 'Needs attention'
      : status?.connected
        ? ['Connected', status.detail].filter(Boolean).join(' · ')
        : status
          ? 'Not connected'
          : null
  const shownChip = hasKey || status?.checking ? chip : null
  const locked = disabled || busy !== null

  // The actions band at the card's foot, the same in every provider's
  // account card: change the key on the left, take it away on the right.
  const actions = (
    <footer className="-mx-4 -mb-4 mt-1 flex flex-wrap items-center justify-between gap-2 border-t border-edge px-4 py-2.5">
      <Button size="sm" variant="secondary" onClick={choose} disabled={locked}>
        <SquarePen aria-hidden />
        Replace
      </Button>
      <Button
        size="sm"
        variant="destructive"
        onClick={() => void remove()}
        disabled={locked}
      >
        {busy === 'remove' ? (
          <LoaderCircle className="iii-ui-spin" aria-hidden />
        ) : (
          <Trash2 aria-hidden />
        )}
        {busy === 'remove' ? 'Removing…' : 'Remove'}
      </Button>
    </footer>
  )

  let body: ReactNode
  let footer: ReactNode = null
  if (secretsUp === undefined) {
    body = <Skeleton className="h-9 w-full" />
  } else if (!secretsUp) {
    body = (
      <div className="flex flex-col gap-2">
        <p className="text-sm leading-relaxed text-ink-faint">
          The <span className="font-mono">secrets</span> worker, which keeps API
          keys for llm-router, is not running.
        </p>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="secondary"
            onClick={() => void install()}
            disabled={locked}
          >
            {busy === 'install' ? (
              <LoaderCircle className="iii-ui-spin" aria-hidden />
            ) : (
              <Play aria-hidden />
            )}
            {busy === 'install'
              ? 'Starting the secrets worker…'
              : 'Start the secrets worker'}
          </Button>
          <span className="font-mono text-meta text-ink-ghost">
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
        <p className="text-body leading-relaxed text-ink-faint">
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
          {editing && (value?.trim() || referenced) ? (
            <Button
              size="lg"
              variant="secondary"
              onClick={() => setEditing(false)}
              disabled={locked}
              className="shrink-0"
            >
              <X aria-hidden />
              Cancel
            </Button>
          ) : null}
          <Button
            size="lg"
            onClick={() => void store(pending)}
            disabled={locked || !keyInputReady(pending)}
            className="shrink-0"
          >
            {busy === 'store' ? (
              <LoaderCircle className="iii-ui-spin" aria-hidden />
            ) : (
              <Check aria-hidden />
            )}
            {busy === 'store' ? 'Saving…' : 'Save key'}
          </Button>
        </div>
        <p className="text-xs leading-4 text-ink-faint">
          {keysUrl ? (
            <>
              <a
                href={keysUrl}
                target="_blank"
                rel="noreferrer"
                className="inline-flex items-center gap-1 rounded-sm text-ink hover:underline focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
              >
                Create an API key
                <ExternalLink className="size-4" aria-hidden />
              </a>
              <span aria-hidden className="mx-1.5">
                ·
              </span>
            </>
          ) : null}
          Encrypted on this machine; configuration only gets{' '}
          <span className="font-mono text-ink">{secretRef(name)}</span>.
        </p>
      </div>
    ) : (
      <div className="flex flex-col gap-2">
        {inUseFromEnv}
        <KeyChoice
          name={name}
          detection={detection}
          value={pending}
          onChange={setInput}
          keysUrl={keysUrl}
          disabled={locked}
          stores={stores}
          envFile={envFile}
        />
        <KeyDestination name={name} input={pending} envFile={envFile} />
        <div className="flex items-center justify-end gap-1">
          {editing && (value?.trim() || referenced) ? (
            <Button
              variant="secondary"
              onClick={() => setEditing(false)}
              disabled={locked}
            >
              <X aria-hidden />
              Cancel
            </Button>
          ) : null}
          <Button
            onClick={() => void store(pending)}
            disabled={locked || !keyInputReady(pending)}
          >
            {busy === 'store' ? (
              <LoaderCircle className="iii-ui-spin" aria-hidden />
            ) : (
              <Check aria-hidden />
            )}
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
    )
  } else if (refName) {
    body = (
      <span className="flex min-w-0 flex-col gap-0.5">
        <span data-keep-mono className="truncate font-mono text-sm text-ink">
          {value?.trim()}
        </span>
        <span className="text-body text-ink-faint">
          {meta === undefined
            ? 'Reading the secrets store…'
            : meta
              ? [
                  'Encrypted',
                  meta.hint,
                  meta.updated_at ? updatedLabel(meta.updated_at) : null,
                  handedOutLabel(went),
                ]
                  .filter(Boolean)
                  .join(' · ')
              : `Not in the secrets store`}
        </span>
      </span>
    )
    footer = actions
  } else if (envName) {
    body = (
      <span className="flex min-w-0 flex-col gap-0.5">
        <span data-keep-mono className="truncate font-mono text-sm text-ink">
          {value?.trim()}
        </span>
        <span className="text-body text-ink-faint">
          {meta === undefined
            ? 'Reading the secrets worker…'
            : meta === null
              ? `Not shared with ${consumers.join(', ')} yet`
              : meta.hint
                ? [
                    'Environment variable',
                    meta.hint,
                    `from ${envLocationLabel(meta.location)}`,
                    handedOutLabel(went),
                  ]
                    .filter(Boolean)
                    .join(' · ')
                : `Not set in this project's ${envFile} or the secrets worker's environment`}
        </span>
      </span>
    )
    footer = actions
  } else {
    // A plain-text key or an engine variable: what it is, and the move.
    body = (
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
        <span className="min-w-0 text-body leading-relaxed text-ink-faint">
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
          variant="secondary"
          onClick={() =>
            literal && value
              ? void store({ mode: 'paste', value: value.trim() })
              : choose()
          }
          disabled={locked}
        >
          {busy === 'store' ? (
            <LoaderCircle className="iii-ui-spin" aria-hidden />
          ) : (
            <Lock aria-hidden />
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
        'flex flex-col gap-3 overflow-hidden rounded-xl bg-surface p-4 font-inter text-sm text-ink ring-1 ring-inset ring-edge',
        className,
      )}
    >
      <header className="flex items-center justify-between gap-3">
        <span className="flex min-w-0 items-center gap-2.5">
          <KeyRound className="size-4 shrink-0 text-ink-faint" aria-hidden />
          <span className="text-sm font-medium text-ink">{label}</span>
        </span>
        {shownChip ? <Chip tone={tone}>{shownChip}</Chip> : null}
      </header>
      {body}
      {status?.error && !status.checking && hasKey ? (
        <p className="flex items-start gap-2 text-body leading-relaxed text-warn-strong">
          <CircleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
          <span>{status.error}</span>
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-body leading-relaxed text-alert-strong">
          {error}
        </p>
      ) : null}
      {footer}
    </section>
  )
}
