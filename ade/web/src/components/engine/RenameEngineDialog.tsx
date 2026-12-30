import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogClose, DialogFooter } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { Switch } from '@/components/shadcn/switch'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import {
  ENGINE_NAME_MAX,
  nameForEveryone,
  useKeepsName,
} from '@/lib/engine-name'
import { bootEngineId } from '@/lib/engine-storage'
import { changeEngine, type EngineChoice, NOT_SAVED } from '@/lib/engines'
import { EngineField } from './EngineField'

/*
 * After T3 Code's `RenameEnvironmentDialog`
 * (`apps/web/src/components/settings/RenameEnvironmentDialog.tsx`). There the
 * machine keeps its name. Here an engine with this ADE on it does, and a browser
 * can have another name for it.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

/** Unmounts when closed, so each opening starts from the current name. */
function RenameForm({
  engine,
  onClose,
}: {
  engine: EngineChoice
  onClose: () => void
}) {
  const [name, setName] = useState(engine.name)
  const [problem, setProblem] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  // Only the engine this page is on can be told its name.
  const canTell = useKeepsName() && engine.id === bootEngineId()
  const [wantsAll, setWantsAll] = useState(true)
  const forAll = canTell && wantsAll
  const unchanged =
    name.trim() === engine.name && (!forAll || engine.given || !name.trim())
  const save = async () => {
    if (forAll) {
      setSaving(true)
      try {
        await nameForEveryone(engine.id, name)
      } catch {
        setSaving(false)
        setProblem('Not saved: the engine didn’t take it. Try again.')
        return
      }
    }
    // Named for all, it needs no name of this browser's own any more.
    if (changeEngine(engine.id, { name: forAll ? '' : name })) onClose()
    else {
      setSaving(false)
      setProblem(NOT_SAVED)
    }
  }
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault()
        if (!unchanged && !saving) void save()
      }}
    >
      <div className="flex flex-col gap-4 p-5">
        <div className="flex flex-col gap-1 pr-8">
          <FormDialogTitle>Rename engine</FormDialogTitle>
          <FormDialogDescription>
            {forAll
              ? 'Every device that opens this engine shows the name.'
              : canTell
                ? 'The name shows in this browser only.'
                : 'The name shows in this browser only. To name it for every device, open the engine first.'}
          </FormDialogDescription>
        </div>
        <EngineField
          id="engine-rename"
          label="Name"
          hint={
            engine.home
              ? 'Leave empty to call it this ADE’s engine.'
              : 'Leave empty to name it after the address.'
          }
        >
          <Input
            id="engine-rename"
            autoComplete="off"
            maxLength={ENGINE_NAME_MAX}
            value={name}
            aria-describedby="engine-rename-hint"
            onChange={(event) => setName(event.target.value)}
          />
        </EngineField>
        {canTell ? (
          // biome-ignore lint/a11y/noLabelWithoutControl: the switch inside is its control
          <label className="flex min-h-8 cursor-pointer items-center justify-between gap-3 text-sm text-ink">
            On every device
            <Switch checked={wantsAll} onCheckedChange={setWantsAll} />
          </label>
        ) : null}
        {problem ? (
          <p role="alert" className="text-sm text-destructive-ink">
            {problem}
          </p>
        ) : null}
      </div>
      <DialogFooter className="m-0">
        <DialogClose render={<Button type="button" variant="secondary" />}>
          Cancel
        </DialogClose>
        <Button type="submit" disabled={unchanged || saving}>
          Save
        </Button>
      </DialogFooter>
    </form>
  )
}

export function RenameEngineDialog({
  engine,
  onClose,
}: {
  engine: EngineChoice | null
  onClose: () => void
}) {
  return (
    <Dialog
      open={engine !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <FormDialogContent className="w-[min(26rem,calc(100vw-2rem))] [--dialog-max-width:26rem]">
        {engine ? (
          <RenameForm key={engine.id} engine={engine} onClose={onClose} />
        ) : null}
      </FormDialogContent>
    </Dialog>
  )
}
