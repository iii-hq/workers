import type { LucideIcon } from '@iii-workers/icons'
import { CircleAlert, Cloud, Save, Server } from '@iii-workers/icons'
import { useEffect, useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogFooter } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { Tabs, TabsList, TabsTrigger } from '@/components/shadcn/tabs'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { checkEngine, switchEngine } from '@/lib/engine-switch'
import {
  defaultEngineName,
  displayAddress,
  loadSavedEngines,
  mixedContentError,
  newEngineId,
  parseEngineAddress,
  type SavedEngine,
  savedEngineKind,
  upsertSavedEngine,
} from '@/lib/engines'
import { CloudPanel } from './CloudPanel'

type Source = 'address' | 'cloud'

const SOURCE_OPTIONS: { value: Source; label: string; icon: LucideIcon }[] = [
  { value: 'address', label: 'Address', icon: Server },
  { value: 'cloud', label: 'iii Cloud', icon: Cloud },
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
  /** The check failed: say why, and offer to keep it for later. */
  | { kind: 'failed'; message: string }

function Row({
  id,
  label,
  hint,
  children,
}: {
  id: string
  label: string
  hint?: string
  children: React.ReactNode
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-body font-medium text-ink">
        {label}
      </label>
      {children}
      {hint ? (
        <p id={`${id}-hint`} className="text-xs text-ink-faint">
          {hint}
        </p>
      ) : null}
    </div>
  )
}

/**
 * Add an engine the way the iii app's "Add environment" does: an address,
 * a name, and the optional namespace; plus an access token, since a browser
 * cannot send the `Authorization` header a CLI or the app would. The engine
 * is checked first, then this tab switches to it. The iii Cloud source signs
 * in and opens one of the team's computers instead (`CloudPanel`).
 */
export function AddEngineDialog({
  open,
  onOpenChange,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const ids = useId()
  const [draft, setDraft] = useState<Draft>(EMPTY)
  const [phase, setPhase] = useState<Phase>({ kind: 'editing' })
  const [error, setError] = useState<string | null>(null)
  const [source, setSource] = useState<Source>('address')
  const addressRef = useRef<HTMLInputElement>(null)
  const alertRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (!open) return
    setSource('address')
    setDraft(EMPTY)
    setPhase({ kind: 'editing' })
    setError(null)
  }, [open])

  const failed = phase.kind === 'failed'
  // A failure lands below the fields: bring it into view.
  useEffect(() => {
    if (failed || error) alertRef.current?.scrollIntoView({ block: 'nearest' })
  }, [failed, error])

  const edit = (patch: Partial<Draft>) => {
    setDraft((d) => ({ ...d, ...patch }))
    setError(null)
    if (phase.kind === 'failed') setPhase({ kind: 'editing' })
  }

  /** The engine the form describes, or why it can't be one. */
  const build = (): SavedEngine | string => {
    const parsed = parseEngineAddress(draft.address)
    if (!parsed.ok) return parsed.error
    const insecure = mixedContentError(parsed.url)
    if (insecure) return insecure
    if (loadSavedEngines().some((e) => e.url === parsed.url)) {
      return 'This engine is already in the list.'
    }
    const name = draft.name.trim() || defaultEngineName(parsed.url)
    const token = draft.token.trim()
    const namespace = draft.namespace.trim()
    return {
      id: newEngineId(),
      name,
      url: parsed.url,
      ...(token ? { token } : {}),
      ...(namespace ? { namespace } : {}),
      addedAt: Date.now(),
    }
  }

  const connect = async () => {
    const engine = build()
    if (typeof engine === 'string') {
      setError(engine)
      addressRef.current?.focus()
      return
    }
    setPhase({ kind: 'checking' })
    const result = await checkEngine(engine)
    if (!result.ok) {
      setPhase({ kind: 'failed', message: result.message })
      return
    }
    const saved = result.namespace
      ? { ...engine, namespace: result.namespace }
      : engine
    upsertSavedEngine(saved)
    onOpenChange(false)
    void switchEngine({
      id: saved.id,
      name: saved.name,
      address: displayAddress(saved.url),
      kind: savedEngineKind(saved),
      home: false,
      saved,
    })
  }

  const keepForLater = () => {
    const engine = build()
    if (typeof engine === 'string') {
      setError(engine)
      return
    }
    upsertSavedEngine(engine)
    onOpenChange(false)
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
        className="w-[min(30rem,calc(100vw-2rem))] [--dialog-max-width:30rem]"
        initialFocus={addressRef}
      >
        <form
          noValidate
          aria-busy={checking || undefined}
          onSubmit={(event) => {
            event.preventDefault()
            if (!checking && source === 'address') void connect()
          }}
          className="flex max-h-[min(40rem,calc(100dvh-2rem))] flex-col"
        >
          <div className="flex min-h-0 flex-col gap-4 overflow-y-auto p-5">
            <div className="flex flex-col gap-1 pr-8">
              <FormDialogTitle>Add engine</FormDialogTitle>
              <FormDialogDescription>
                Connect to an iii engine on any machine or on iii Cloud.
              </FormDialogDescription>
            </div>
            {/* Two ways in, one track: the raised tab is where the engine is. */}
            <Tabs
              value={source}
              onValueChange={(next) => {
                setSource(next as Source)
                setError(null)
                setPhase({ kind: 'editing' })
              }}
            >
              <TabsList
                variant="default"
                aria-label="Where the engine is"
                className="w-full"
              >
                {SOURCE_OPTIONS.map(({ value, label, icon: Icon }) => (
                  <TabsTrigger
                    key={value}
                    value={value}
                    // Locked while an address is checked: leaving would let
                    // the check finish and switch after the dialog closed.
                    disabled={checking}
                  >
                    <Icon aria-hidden />
                    {label}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
            {source === 'cloud' ? (
              <CloudPanel onDone={() => onOpenChange(false)} />
            ) : (
              <>
                <Row
                  id={`${ids}-address`}
                  label="Address"
                  hint="A host alone uses port 49134."
                >
                  <Input
                    ref={addressRef}
                    id={`${ids}-address`}
                    name="engine-address"
                    inputMode="url"
                    autoComplete="off"
                    autoCapitalize="off"
                    spellCheck={false}
                    placeholder="ws://127.0.0.1:49134"
                    value={draft.address}
                    aria-invalid={error ? true : undefined}
                    aria-describedby={`${ids}-address-hint`}
                    disabled={checking}
                    onChange={(e) => edit({ address: e.target.value })}
                  />
                </Row>
                <Row
                  id={`${ids}-name`}
                  label="Name"
                  hint="Leave empty to name it after the address."
                >
                  <Input
                    id={`${ids}-name`}
                    name="engine-name"
                    autoComplete="off"
                    placeholder="Optional"
                    value={draft.name}
                    aria-describedby={`${ids}-name-hint`}
                    disabled={checking}
                    onChange={(e) => edit({ name: e.target.value })}
                  />
                </Row>
                <Row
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
                    onChange={(e) => edit({ token: e.target.value })}
                  />
                </Row>
                <Row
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
                </Row>
              </>
            )}
            {source === 'address' && (error || phase.kind === 'failed') ? (
              <div>
                <div
                  ref={alertRef}
                  role="alert"
                  data-add-engine-error
                  className="flex scroll-mb-5 gap-2.5 rounded-lg border border-destructive/30 bg-destructive/10 p-3 font-inter text-sm font-normal"
                >
                  <CircleAlert
                    aria-hidden
                    className="mt-0.5 size-4 shrink-0 text-destructive"
                  />
                  <div className="flex min-w-0 flex-1 flex-col gap-2.5">
                    <p className="text-ink text-pretty">
                      {error ?? (phase.kind === 'failed' ? phase.message : '')}
                    </p>
                    {phase.kind === 'failed' && !error ? (
                      <Button
                        type="button"
                        variant="secondary"
                        size="sm"
                        className="self-start"
                        onClick={keepForLater}
                      >
                        <Save aria-hidden className="size-4" />
                        Save without connecting
                      </Button>
                    ) : null}
                  </div>
                </div>
              </div>
            ) : null}
          </div>
          <DialogFooter className="m-0 shrink-0">
            <Button
              type="button"
              size="lg"
              variant="secondary"
              disabled={checking}
              onClick={() => onOpenChange(false)}
            >
              {source === 'cloud' ? 'Close' : 'Cancel'}
            </Button>
            {source === 'address' ? (
              <Button type="submit" size="lg" disabled={checking}>
                {checking
                  ? 'Connecting'
                  : phase.kind === 'failed'
                    ? 'Try again'
                    : 'Add and switch'}
              </Button>
            ) : null}
          </DialogFooter>
        </form>
      </FormDialogContent>
    </Dialog>
  )
}
