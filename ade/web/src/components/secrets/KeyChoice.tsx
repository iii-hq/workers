import { ExternalLink } from '@iii-workers/icons'
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import { Input } from '@/components/ui/Input'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import {
  DEFAULT_ENV_FILE,
  defaultKeyInput,
  envRef,
  envSource,
  type KeyDetection,
  type KeyInput,
  type KeyStore,
  keyStore,
  preferredSource,
  secretRef,
  sourceLabel,
} from '@/lib/secrets'
import { cn } from '@/lib/utils'

const STORE_OPTIONS: { value: KeyStore; label: string }[] = [
  { value: 'vault', label: 'Encrypted' },
  { value: 'env', label: 'Environment variable' },
]

/** One place a key can come from, and what picking it stores. */
interface Choice {
  label: string
  /** The key's masked hint. */
  meta?: string
  input: KeyInput
}

/** Encrypted: the key already stored, the one found here, or a pasted one. */
function vaultChoices(
  detection: KeyDetection | null,
  pasted: string,
): Choice[] {
  const found = preferredSource(detection)
  const choices: Choice[] = []
  if (detection?.stored) {
    choices.push({
      label: 'Use the key already in the secrets store',
      meta: detection.stored_hint ?? undefined,
      input: { mode: 'stored' },
    })
  }
  if (found) {
    choices.push({
      label: `Use the key from ${sourceLabel(found)}`,
      meta: found.hint,
      input: { mode: 'import', source: found.kind },
    })
  }
  if (choices.length > 0) {
    choices.push({
      label: 'Paste a different key',
      input: { mode: 'paste', value: pasted },
    })
  }
  return choices
}

/** As a variable: the one already set, a copy of the shell's, or a pasted one. */
function envChoices(
  name: string,
  envFile: string,
  detection: KeyDetection | null,
  pasted: string,
): Choice[] {
  const current = envSource(detection)
  const shell = current
    ? undefined
    : detection?.sources.find((source) => source.kind === 'login_shell')
  const paste: KeyInput = { mode: 'paste', value: pasted, store: 'env' }
  if (current) {
    return [
      {
        label: `Use ${name} from ${sourceLabel(current)}`,
        meta: current.hint,
        input: { mode: 'env' },
      },
      { label: `Paste a different key into ${envFile}`, input: paste },
    ]
  }
  if (shell) {
    return [
      {
        label: `Copy the key from ${sourceLabel(shell)} into ${envFile}`,
        meta: shell.hint,
        input: { mode: 'import', source: shell.kind, store: 'env' },
      },
      { label: `Paste a key into ${envFile}`, input: paste },
    ]
  }
  return []
}

/**
 * How a key gets to the secrets worker. Encrypted (the default): the one
 * already stored under its name, the one found on this machine (imported by
 * the secrets worker, never shown here), or a pasted one. As an environment
 * variable, when the consumer reads `env://` references: the variable as it
 * already is in the env file the secrets worker is configured with (`.env`
 * by default), a copy of the one in the shell profile, or a pasted one
 * written to that file. Shared by the setup wizard and
 * every key field, so choosing a key reads the same everywhere.
 */
export function KeyChoice({
  name,
  detection,
  value,
  onChange,
  keysUrl,
  disabled,
  stores = ['vault'],
  envFile = DEFAULT_ENV_FILE,
  className,
}: {
  /** The secret name; also the variable the key was looked up under. */
  name: string
  className?: string
  detection: KeyDetection | null
  value: KeyInput | undefined
  onChange: (next: KeyInput) => void
  keysUrl?: string
  disabled?: boolean
  /** Where the consumer can read the key from; `env` adds the choice. */
  stores?: readonly KeyStore[]
  /** The secrets worker's env file, by name (`.env.staging`). */
  envFile?: string
}) {
  const store = value ? keyStore(value) : 'vault'
  const pasted = value?.mode === 'paste' ? value.value : ''
  const choices =
    store === 'env'
      ? envChoices(name, envFile, detection, pasted)
      : vaultChoices(detection, pasted)
  const mode = value?.mode ?? choices[0]?.input.mode ?? 'paste'
  return (
    <fieldset
      className={cn('@container flex flex-col gap-1.5', className)}
      disabled={disabled}
    >
      <legend className="sr-only">{`Where ${name} comes from`}</legend>
      {stores.includes('env') && stores.includes('vault') ? (
        <SegmentedControl
          variant="radio"
          aria-label={`Where to keep ${name}`}
          value={store}
          onChange={(next) => onChange(defaultKeyInput(detection, next))}
          options={STORE_OPTIONS}
          className="mb-1 w-full @md:w-fit"
          itemClassName="flex-1 @md:flex-none pointer-coarse:h-11"
        />
      ) : null}
      {choices.length > 0 ? (
        <RadioGroup
          aria-label={`Where ${name} comes from`}
          value={mode}
          onValueChange={(next) => {
            const picked = choices.find((choice) => choice.input.mode === next)
            if (picked) onChange(picked.input)
          }}
          disabled={disabled}
        >
          {choices.map((choice) => (
            <KeyOption key={choice.input.mode} {...choice} />
          ))}
        </RadioGroup>
      ) : null}
      {mode === 'paste' ? (
        <PasteInput
          name={name}
          value={pasted}
          onChange={(next) => onChange({ mode: 'paste', value: next, store })}
          keysUrl={keysUrl}
        />
      ) : null}
    </fieldset>
  )
}

/** Where the chosen key ends up, and the reference configuration gets. */
export function KeyDestination({
  name,
  input,
  className,
  envFile = DEFAULT_ENV_FILE,
}: {
  name: string
  input: KeyInput
  className?: string
  /** The secrets worker's env file, by name. */
  envFile?: string
}) {
  return (
    <p
      className={
        className ?? 'text-body text-pretty wrap-anywhere text-ink-faint'
      }
    >
      {keyStore(input) === 'env' ? (
        <>
          The secrets worker reads <span className="font-mono">{name}</span>{' '}
          from this project's <span className="font-mono">{envFile}</span>, and
          configuration gets{' '}
          <span data-keep-mono className="font-mono text-ink">
            {envRef(name)}
          </span>
          .
        </>
      ) : (
        <>
          Encrypted on this machine; configuration gets{' '}
          <span data-keep-mono className="font-mono text-ink">
            {secretRef(name)}
          </span>
          , never the key.
        </>
      )}
    </p>
  )
}

function PasteInput({
  name,
  value,
  onChange,
  keysUrl,
}: {
  name: string
  value: string
  onChange: (next: string) => void
  keysUrl?: string
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <Input
        type="password"
        autoComplete="off"
        spellCheck={false}
        aria-label={name}
        placeholder={`Paste your ${name}`}
        value={value}
        onChange={onChange}
      />
      {keysUrl ? (
        <a
          href={keysUrl}
          target="_blank"
          rel="noreferrer"
          className="inline-flex w-fit items-center gap-1 rounded-sm text-xs text-ink-faint pointer-coarse:min-h-11 pointer-coarse:text-body hover:text-ink focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
        >
          Create an API key
          <ExternalLink className="size-4" aria-hidden />
        </a>
      ) : null}
    </div>
  )
}

function KeyOption({ label, meta, input }: Choice) {
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: the radio below renders the control (a role="radio" plus its hidden input)
    <label className="flex min-h-7 cursor-pointer items-center gap-2.5 rounded-md pointer-coarse:min-h-11">
      <RadioGroupItem value={input.mode} />
      <span className="min-w-0 flex-1 text-body text-ink pointer-coarse:text-base">
        {label}
      </span>
      {meta ? (
        <span className="shrink-0 font-mono text-xs text-ink-faint">
          {meta}
        </span>
      ) : null}
    </label>
  )
}
