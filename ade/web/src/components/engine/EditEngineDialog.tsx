import { useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogClose, DialogFooter } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { useMounted } from '@/hooks/use-mounted'
import {
  editedElsewhere,
  editedEngine,
  engineEdit,
  keepsToken,
  savedToken,
} from '@/lib/edit-engine'
import { checkEngine, reloadEngine, switchEngine } from '@/lib/engine-switch'
import {
  addressOf,
  engineChoice,
  loadSavedEngines,
  mayStay,
  NOT_SAVED,
  type SavedEngine,
  upsertSavedEngine,
} from '@/lib/engines'
import { EngineField } from './EngineField'

/** What to edit, and the field to start in. */
export interface EngineEditing {
  engine: SavedEngine
  field: 'address' | 'token'
}

/** Unmounts when closed, so each opening starts from what is saved. */
function EditForm({
  engine,
  current,
  inputs,
  onBusy,
  onSwitch,
  onClose,
}: {
  engine: SavedEngine
  current: boolean
  inputs: Record<
    EngineEditing['field'],
    React.RefObject<HTMLInputElement | null>
  >
  onBusy: (busy: boolean) => void
  onSwitch?: () => void
  onClose: () => void
}) {
  const id = useId()
  const [draft, setDraft] = useState(() => engineEdit(engine))
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const mounted = useMounted()
  const edit = (patch: Partial<typeof draft>) => {
    setDraft((was) => ({ ...was, ...patch }))
    setError(null)
  }
  const hadToken = savedToken(engine) !== undefined
  const keeps = keepsToken(engine, draft.address)

  /** The edit on the newest entry, or why there is none. */
  const edited = (): SavedEngine | string => {
    const list = loadSavedEngines()
    const now = list.find((e) => e.id === engine.id)
    if (!now) return 'This engine was removed in another tab.'
    if (editedElsewhere(engine, now)) {
      return 'This engine was changed in another tab. Close this and open it again.'
    }
    return editedEngine(now, draft, list)
  }

  const save = async () => {
    let next = edited()
    if (typeof next !== 'string' && current) {
      // The page loads again on it, so it has to answer first.
      setBusy(true)
      onBusy(true)
      const result = await checkEngine(next)
      // The person left meanwhile: nothing changes behind their back.
      if (!mounted.current) return
      setBusy(false)
      onBusy(false)
      if (!result.ok) {
        setError(result.message)
        return
      }
      // Its name or icon may have changed during the check.
      next = edited()
      // As when it was added: where its project runs.
      if (typeof next !== 'string' && result.namespace) {
        next = { ...next, namespace: result.namespace }
      }
    }
    if (typeof next === 'string') {
      setError(next)
      inputs.address.current?.focus()
      return
    }
    if (!upsertSavedEngine(next)) {
      setError(NOT_SAVED)
      return
    }
    onClose()
    if (!current) return
    if (mayStay(next)) {
      reloadEngine(engineChoice(next).name)
      return
    }
    // Another address: the question comes over the workspace.
    onSwitch?.()
    void switchEngine(engineChoice(next))
  }

  return (
    <form
      noValidate
      aria-busy={busy || undefined}
      onSubmit={(event) => {
        event.preventDefault()
        if (!busy) void save()
      }}
      className="flex max-h-[min(40rem,calc(100dvh-2rem))] flex-col"
    >
      <div className="flex min-h-0 flex-col gap-4 overflow-y-auto p-5">
        <div className="flex flex-col gap-1 pr-8">
          <FormDialogTitle>Edit {engineChoice(engine).name}</FormDialogTitle>
          <FormDialogDescription>
            {current
              ? 'This tab is on this engine. It loads again once the engine answers.'
              : 'Its name, its icon and what this browser keeps for it stay.'}
          </FormDialogDescription>
        </div>
        <EngineField
          id={`${id}-address`}
          label="Address"
          hint="A host alone uses port 49134."
        >
          <Input
            ref={inputs.address}
            id={`${id}-address`}
            inputMode="url"
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            value={draft.address}
            aria-invalid={error ? true : undefined}
            aria-describedby={`${id}-address-hint`}
            disabled={busy}
            onChange={(event) => {
              const address = event.target.value
              // A token is for the address it was typed for.
              const moved = addressOf(address) !== addressOf(draft.address)
              edit({ address, ...(moved ? { token: '' } : {}) })
            }}
          />
        </EngineField>
        <EngineField
          id={`${id}-token`}
          label="Access token"
          hint={
            !hadToken
              ? 'Only if the engine asks for one. Kept in this browser.'
              : !keeps
                ? 'The saved token isn’t used for another address. Enter it again if this engine asks for one.'
                : draft.dropToken
                  ? 'The saved token is removed when you save.'
                  : 'Leave empty to keep the saved token.'
          }
        >
          <div className="flex items-center gap-2">
            <Input
              ref={inputs.token}
              id={`${id}-token`}
              type="password"
              autoComplete="off"
              placeholder={keeps && !draft.dropToken ? 'Saved' : 'Optional'}
              value={draft.token}
              aria-describedby={`${id}-token-hint`}
              disabled={busy}
              onChange={(event) => edit({ token: event.target.value })}
            />
            {keeps ? (
              <Button
                type="button"
                variant="secondary"
                disabled={busy}
                onClick={() => edit({ dropToken: !draft.dropToken, token: '' })}
              >
                {draft.dropToken ? 'Keep it' : 'Remove'}
              </Button>
            ) : null}
          </div>
        </EngineField>
        <EngineField
          id={`${id}-namespace`}
          label="Namespace"
          hint="Leave empty to use the engine’s own."
        >
          <Input
            id={`${id}-namespace`}
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            placeholder="Found when you connect"
            value={draft.namespace}
            aria-describedby={`${id}-namespace-hint`}
            disabled={busy}
            onChange={(event) => edit({ namespace: event.target.value })}
          />
        </EngineField>
        {error ? (
          <p
            role="alert"
            className="text-sm text-pretty text-destructive-ink wrap-anywhere"
          >
            {error}
          </p>
        ) : null}
      </div>
      <DialogFooter className="m-0 shrink-0">
        <DialogClose
          disabled={busy}
          render={<Button type="button" variant="secondary" />}
        >
          Cancel
        </DialogClose>
        <Button type="submit" disabled={busy}>
          {busy ? 'Connecting' : current ? 'Save and reload' : 'Save'}
        </Button>
      </DialogFooter>
    </form>
  )
}

/** Change where a saved engine is and how it is reached. */
export function EditEngineDialog({
  editing,
  currentId,
  onSwitch,
  onClose,
}: {
  editing: EngineEditing | null
  /** The engine this tab is on. */
  currentId: string
  /** This tab is about to switch to the address it was given. */
  onSwitch?: () => void
  onClose: () => void
}) {
  const inputs = {
    address: useRef<HTMLInputElement>(null),
    token: useRef<HTMLInputElement>(null),
  }
  const [busy, setBusy] = useState(false)
  return (
    <Dialog
      open={editing !== null}
      onOpenChange={(open) => {
        if (!open && !busy) onClose()
      }}
    >
      <FormDialogContent
        className="w-[min(30rem,calc(100vw-2rem))] [--dialog-max-width:30rem]"
        initialFocus={inputs[editing?.field ?? 'address']}
      >
        {editing ? (
          <EditForm
            key={editing.engine.id}
            engine={editing.engine}
            current={editing.engine.id === currentId}
            inputs={inputs}
            onBusy={setBusy}
            onSwitch={onSwitch}
            onClose={onClose}
          />
        ) : null}
      </FormDialogContent>
    </Dialog>
  )
}
