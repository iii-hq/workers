import {
  ChevronRight,
  CircleAlert,
  Cloud,
  type LucideIcon,
  Server,
} from '@iii-workers/icons'
import { useEffect, useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from '@/components/shadcn/collapsible'
import { Dialog, DialogFooter } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { Pressable } from '@/components/ui/Pressable'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { useMounted } from '@/hooks/use-mounted'
import { editedElsewhere, engineAt, savedToken } from '@/lib/edit-engine'
import { bootEngineId } from '@/lib/engine-storage'
import { checkEngine, switchEngine } from '@/lib/engine-switch'
import {
  changeEngine,
  defaultEngineName,
  ENGINE_NAME_MAX,
  engineChoice,
  loadSavedEngines,
  mixedContentError,
  NOT_SAVED,
  newEngineId,
  parseEngineAddress,
  type SavedEngine,
  serverOf,
  splitToken,
  upsertSavedEngine,
} from '@/lib/engines'
import { CloudPanel } from './CloudPanel'
import { EngineField } from './EngineField'

type Source = 'address' | 'cloud'

const SOURCES: {
  value: Source
  title: string
  description: string
  icon: LucideIcon
}[] = [
  {
    value: 'address',
    title: 'Address',
    description: 'An engine on this machine, your network or the internet.',
    icon: Server,
  },
  {
    value: 'cloud',
    title: 'iii Cloud',
    description: 'Sign in and open one of your team’s computers.',
    icon: Cloud,
  },
]

interface Draft {
  address: string
  name: string
  token: string
  namespace: string
}

const EMPTY: Draft = { address: '', name: '', token: '', namespace: '' }

type Phase =
  | { kind: 'editing' }
  | { kind: 'checking' }
  /** The check failed: say why, and offer to add it all the same. */
  | { kind: 'failed'; message: string }
  /** It is in the list already; `token` when another one came with it. */
  | { kind: 'known'; engine: SavedEngine; token?: string }

/** Whether this dialog may give it another token. The engine this tab is on
 *  has to load again with it, which "Edit address…" does. */
function takesToken(engine: SavedEngine): boolean {
  return !engine.cloud && engine.id !== bootEngineId()
}

/** "You have this one", and what is different about it. */
function knownText(engine: SavedEngine, token: string | undefined): string {
  const how =
    engine.id === bootEngineId()
      ? ', and this tab is on it'
      : engine.off
        ? ', switched off'
        : ''
  const about = !token
    ? ''
    : takesToken(engine)
      ? ' It is saved with another access token, or none.'
      : engine.cloud
        ? ' It needs no access token: the ADE signs in to iii Cloud.'
        : ' Give it another access token with “Edit address…” in Settings › Engines.'
  return `You have this one: ${engine.name}${how}.${about}`
}

/**
 * Add an engine: its address, an access token when it asks for one (a browser
 * cannot send the `Authorization` header a CLI would), a name and a
 * namespace. It is checked first. "Add" stays on this tab's engine, "Add and
 * open" moves the tab there. The iii Cloud card signs in and opens one of the
 * team's computers instead (`CloudPanel`).
 *
 * After T3 Code's `AddEnvironmentDialog`
 * (`apps/web/src/components/settings/AddEnvironmentDialog.tsx`).
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
export function AddEngineDialog({
  open,
  onOpenChange,
  onSwitch,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** This tab is about to switch to an engine. */
  onSwitch?: () => void
}) {
  const ids = useId()
  const [draft, setDraft] = useState<Draft>(EMPTY)
  const [phase, setPhase] = useState<Phase>({ kind: 'editing' })
  const [error, setError] = useState<string | null>(null)
  const [source, setSource] = useState<Source>('address')
  /** Which button is checking, for its label. */
  const [going, setGoing] = useState(false)
  /** The server the token was entered for; `null` while there is none. */
  const tokenFor = useRef<string | null>(null)
  const addressRef = useRef<HTMLInputElement>(null)
  const alertRef = useRef<HTMLDivElement>(null)
  const mounted = useMounted()

  useEffect(() => {
    if (!open) return
    setSource('address')
    setDraft(EMPTY)
    setPhase({ kind: 'editing' })
    setError(null)
    tokenFor.current = null
  }, [open])

  const alerting =
    error !== null || phase.kind === 'failed' || phase.kind === 'known'
  // An alert lands below the fields: bring it into view. The check switched
  // off what had the keyboard, so its action takes it.
  const answered = phase.kind === 'failed' || phase.kind === 'known'
  useEffect(() => {
    if (!alerting) return
    alertRef.current?.scrollIntoView?.({ block: 'nearest' })
    if (answered) alertRef.current?.querySelector('button')?.focus()
  }, [alerting, answered])

  const edit = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }))
    setError(null)
    setPhase({ kind: 'editing' })
  }

  /** A token is for the server it was entered for: with another one in the
   *  address it goes. Typed before any address, it waits for the first that
   *  is finished (`bindToken`). */
  const editAddress = (address: string) => {
    const server = tokenFor.current
    const moved = server !== null && serverOf(address) !== server
    if (moved) tokenFor.current = null
    edit({ address, ...(moved ? { token: '' } : {}) })
  }
  const editToken = (token: string, address = draft.address) => {
    tokenFor.current = token ? serverOf(address) : null
    edit({ address, token })
  }

  const bindToken = (address: string) => {
    if (draft.token && tokenFor.current === null) {
      tokenFor.current = serverOf(address)
    }
  }

  /** "You have this one", with the token that came along if it is another. */
  const knownPhase = (engine: SavedEngine, token: string): Phase => ({
    kind: 'known',
    engine,
    token: token && token !== savedToken(engine) ? token : undefined,
  })

  /** The engine the form describes; `null` once the form says why it is none. */
  const build = (): SavedEngine | null => {
    const parsed = parseEngineAddress(draft.address)
    const problem = parsed.ok ? mixedContentError(parsed.url) : parsed.error
    if (!parsed.ok || problem) {
      setError(problem)
      addressRef.current?.focus()
      return null
    }
    // A token pasted with the address belongs in its own field.
    const { url, token: pasted } = splitToken(parsed.url)
    bindToken(url)
    const token = pasted || draft.token.trim()
    const known = engineAt(url, loadSavedEngines())
    if (known) {
      setPhase(knownPhase(known, token))
      return null
    }
    const namespace = draft.namespace.trim()
    return {
      id: newEngineId(),
      name: draft.name.trim() || defaultEngineName(url),
      url,
      ...(token ? { token } : {}),
      ...(namespace ? { namespace } : {}),
      addedAt: Date.now(),
    }
  }

  const go = (engine: SavedEngine) => {
    onOpenChange(false)
    onSwitch?.()
    void switchEngine(engineChoice(engine))
  }

  const add = async ({ check, visit }: { check: boolean; visit: boolean }) => {
    setError(null)
    const engine = build()
    if (!engine) return
    if (check) {
      setGoing(visit)
      setPhase({ kind: 'checking' })
      const result = await checkEngine(engine)
      // The person left meanwhile: nothing is added behind their back.
      if (!mounted.current) return
      if (!result.ok) {
        setPhase({ kind: 'failed', message: result.message })
        return
      }
      if (result.namespace) engine.namespace = result.namespace
      // Another tab can have added it during the check.
      const known = engineAt(engine.url, loadSavedEngines())
      if (known) {
        setPhase(knownPhase(known, engine.token ?? ''))
        return
      }
    }
    if (!upsertSavedEngine(engine)) {
      setPhase({ kind: 'editing' })
      setError(NOT_SAVED)
      return
    }
    if (visit) go(engine)
    else onOpenChange(false)
  }

  /** Give the one that is there the token from the form, once it takes it. */
  const takeToken = async (engine: SavedEngine, token: string) => {
    setError(null)
    const { url } = splitToken(engine.url)
    setGoing(false)
    setPhase({ kind: 'checking' })
    const result = await checkEngine({ ...engine, url, token })
    if (!mounted.current) return
    // The newest entry: another tab may have changed or removed it.
    const now = loadSavedEngines().find((e) => e.id === engine.id)
    const problem = !result.ok
      ? `${engine.name} keeps its earlier token. ${result.message}`
      : !now || editedElsewhere(engine, now)
        ? 'This engine was changed in another tab. Try again.'
        : upsertSavedEngine({ ...now, url, token })
          ? null
          : NOT_SAVED
    if (problem === null) {
      onOpenChange(false)
      return
    }
    setPhase({ kind: 'editing' })
    setError(problem)
  }

  /** Open the one that is there, on again if it was switched off. */
  const openKnown = (engine: SavedEngine) => {
    if (engine.off && !changeEngine(engine.id, { off: false })) {
      setPhase({ kind: 'editing' })
      setError(NOT_SAVED)
      return
    }
    go(engine)
  }

  const checking = phase.kind === 'checking'

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!checking) onOpenChange(next)
      }}
    >
      <FormDialogContent
        data-add-engine
        className="w-[min(34rem,calc(100vw-2rem))] [--dialog-max-width:34rem]"
        initialFocus={addressRef}
      >
        <form
          noValidate
          aria-busy={checking || undefined}
          onSubmit={(event) => {
            event.preventDefault()
            if (checking || source !== 'address') return
            void add({ check: true, visit: false })
          }}
          className="@container flex max-h-[min(44rem,calc(100dvh-2rem))] flex-col"
        >
          <div className="flex min-h-0 flex-col gap-4 overflow-y-auto p-5">
            <div className="flex flex-col gap-1 pr-8">
              <FormDialogTitle>Add engine</FormDialogTitle>
              <FormDialogDescription>
                Work on another iii engine from this ADE.
              </FormDialogDescription>
            </div>
            <fieldset
              aria-label="Where the engine is"
              className="grid gap-3 @md:grid-cols-2"
            >
              {SOURCES.map(({ value, title, description, icon: Icon }) => (
                <Pressable
                  key={value}
                  aria-pressed={source === value}
                  // Locked while an address is checked: leaving would let the
                  // check finish and add it after the dialog closed.
                  disabled={checking}
                  onClick={() => {
                    if (source === value) return
                    setSource(value)
                    setError(null)
                    setPhase({ kind: 'editing' })
                  }}
                  className="group flex items-start gap-3 rounded-lg border border-border p-3 text-left hover:bg-surface-hover aria-pressed:border-primary/50 aria-pressed:bg-primary/5 forced-colors:aria-pressed:outline-2 forced-colors:aria-pressed:outline-solid"
                >
                  <span className="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-md border border-border bg-background text-muted-foreground group-aria-pressed:border-primary/30 group-aria-pressed:bg-primary/10 group-aria-pressed:text-primary dark:group-aria-pressed:text-foreground">
                    <Icon aria-hidden className="size-4" />
                  </span>
                  <span className="min-w-0">
                    <span className="block text-sm font-medium text-foreground">
                      {title}
                    </span>
                    <span className="mt-0.5 block text-xs text-muted-foreground">
                      {description}
                    </span>
                  </span>
                </Pressable>
              ))}
            </fieldset>
            {source === 'cloud' ? (
              <CloudPanel
                onDone={() => {
                  onOpenChange(false)
                  onSwitch?.()
                }}
              />
            ) : (
              <>
                <div className="grid items-start gap-4 @md:grid-cols-[minmax(0,1fr)_12rem]">
                  <EngineField
                    id={`${ids}-address`}
                    label="Address"
                    hint="A host alone uses port 49134. An address with a token fills both fields."
                  >
                    <Input
                      ref={addressRef}
                      id={`${ids}-address`}
                      name="engine-address"
                      dir="ltr"
                      inputMode="url"
                      autoComplete="off"
                      autoCapitalize="off"
                      spellCheck={false}
                      placeholder="ws://127.0.0.1:49134"
                      value={draft.address}
                      aria-invalid={error ? true : undefined}
                      aria-describedby={`${ids}-address-hint`}
                      disabled={checking}
                      onChange={(e) => editAddress(e.target.value)}
                      onBlur={() => bindToken(draft.address)}
                      onPaste={(event) => {
                        // What the field would say, wherever it is pasted.
                        const { value, selectionStart, selectionEnd } =
                          event.currentTarget
                        const parsed = parseEngineAddress(
                          value.slice(0, selectionStart ?? 0) +
                            event.clipboardData.getData('text') +
                            value.slice(selectionEnd ?? value.length),
                        )
                        if (!parsed.ok) return
                        const { url, token } = splitToken(parsed.url)
                        if (!token) return
                        event.preventDefault()
                        editToken(token, url)
                      }}
                    />
                  </EngineField>
                  <EngineField
                    id={`${ids}-token`}
                    label="Access token"
                    hint="Only if the engine asks for one. Kept in this browser."
                  >
                    <Input
                      id={`${ids}-token`}
                      name="engine-token"
                      type="password"
                      autoComplete="off"
                      placeholder="Optional"
                      value={draft.token}
                      aria-describedby={`${ids}-token-hint`}
                      disabled={checking}
                      onChange={(e) => editToken(e.target.value)}
                    />
                  </EngineField>
                </div>
                <EngineField
                  id={`${ids}-name`}
                  label="Name"
                  hint="Leave empty to name it after the address."
                >
                  <Input
                    id={`${ids}-name`}
                    name="engine-name"
                    autoComplete="off"
                    placeholder="Optional"
                    maxLength={ENGINE_NAME_MAX}
                    value={draft.name}
                    aria-describedby={`${ids}-name-hint`}
                    disabled={checking}
                    onChange={(e) => edit({ name: e.target.value })}
                  />
                </EngineField>
                <Collapsible>
                  <CollapsibleTrigger
                    render={
                      <Button
                        type="button"
                        variant="quiet"
                        size="sm"
                        className="group -ml-2.5"
                      />
                    }
                  >
                    <ChevronRight
                      aria-hidden
                      className="transition-transform duration-150 group-data-panel-open:rotate-90 motion-reduce:transition-none"
                    />
                    {/* Folded away, it still counts. */}
                    {draft.namespace.trim()
                      ? `More · ${draft.namespace.trim()}`
                      : 'More'}
                  </CollapsibleTrigger>
                  <CollapsibleContent className="mt-2">
                    <EngineField
                      id={`${ids}-namespace`}
                      label="Namespace"
                      hint="Leave empty to use the engine’s own."
                    >
                      <Input
                        id={`${ids}-namespace`}
                        name="engine-namespace"
                        autoComplete="off"
                        autoCapitalize="off"
                        spellCheck={false}
                        placeholder="Found when you connect"
                        value={draft.namespace}
                        aria-describedby={`${ids}-namespace-hint`}
                        disabled={checking}
                        onChange={(e) => edit({ namespace: e.target.value })}
                      />
                    </EngineField>
                  </CollapsibleContent>
                </Collapsible>
              </>
            )}
            {source === 'address' && alerting ? (
              <div ref={alertRef} className="scroll-mb-5">
                <StatusPanel
                  role="alert"
                  data-add-engine-error
                  variant={!error && phase.kind === 'known' ? 'info' : 'alert'}
                  icon={<CircleAlert size={18} />}
                  headline={
                    error ??
                    (phase.kind === 'failed'
                      ? phase.message
                      : phase.kind === 'known'
                        ? knownText(phase.engine, phase.token)
                        : null)
                  }
                >
                  {error ? null : phase.kind === 'failed' ? (
                    <Button
                      type="button"
                      variant="secondary"
                      size="sm"
                      className="self-start"
                      onClick={() => void add({ check: false, visit: false })}
                    >
                      Add anyway
                    </Button>
                  ) : phase.kind === 'known' ? (
                    <div className="flex flex-wrap gap-2">
                      {phase.token && takesToken(phase.engine) ? (
                        <Button
                          type="button"
                          variant="secondary"
                          size="sm"
                          onClick={() =>
                            void takeToken(phase.engine, phase.token ?? '')
                          }
                        >
                          Use this token
                        </Button>
                      ) : null}
                      {phase.engine.id === bootEngineId() ? null : (
                        <Button
                          type="button"
                          variant="secondary"
                          size="sm"
                          onClick={() => openKnown(phase.engine)}
                        >
                          {phase.engine.off ? 'Switch on and open' : 'Open'}
                        </Button>
                      )}
                    </div>
                  ) : null}
                </StatusPanel>
              </div>
            ) : null}
          </div>
          {/* Closing is the X at the top: the footer only holds the actions. */}
          {source === 'address' ? (
            <DialogFooter className="m-0 shrink-0">
              <Button
                type="button"
                variant="secondary"
                disabled={checking}
                onClick={() => void add({ check: true, visit: true })}
              >
                {checking && going ? 'Connecting' : 'Add and open'}
              </Button>
              <Button type="submit" disabled={checking}>
                {checking && !going ? 'Connecting' : 'Add'}
              </Button>
            </DialogFooter>
          ) : null}
        </form>
      </FormDialogContent>
    </Dialog>
  )
}
