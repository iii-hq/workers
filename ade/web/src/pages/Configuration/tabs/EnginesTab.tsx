import { Plus } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { AddEngineDialog } from '@/components/engine/AddEngineDialog'
import {
  EditEngineDialog,
  type EngineEditing,
} from '@/components/engine/EditEngineDialog'
import { forgetEngine, useHomeAddress } from '@/components/engine/EngineHost'
import { useEngineChoices } from '@/components/engine/EngineList'
import { RemoveEngineDialog } from '@/components/engine/RemoveEngineDialog'
import { RenameEngineDialog } from '@/components/engine/RenameEngineDialog'
import { Button } from '@/components/shadcn/button'
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from '@/components/shadcn/empty'
import { connectionStatusLabel } from '@/components/workspace/EngineIndicator'
import { useEngineConnection } from '@/hooks/use-engine-connection'
import { editedElsewhere } from '@/lib/edit-engine'
import {
  checkEngines,
  engineStatus,
  useEngineStatus,
} from '@/lib/engine-checks'
import { bootEngineId } from '@/lib/engine-storage'
import { reloadEngine, switchEngine } from '@/lib/engine-switch'
import {
  changeEngine,
  connectedEngine,
  type EngineChange,
  type EngineChoice,
  mayStay,
  NOT_SAVED,
} from '@/lib/engines'
import {
  SettingsList,
  SettingsPageBody,
  SettingsSection,
} from '../components/primitives'
import { EngineRow, type RowState, rowState } from './EngineRow'

/**
 * Check the engines this tab isn't on when the page opens, when the person
 * comes back to the window and when one is new or edited; never on a timer.
 */
function useChecks(others: readonly EngineChoice[]): void {
  const latest = useRef(others)
  const leaving = useRef<AbortSignal | undefined>(undefined)
  useEffect(() => {
    const controller = new AbortController()
    leaving.current = controller.signal
    const look = () => {
      if (document.visibilityState === 'hidden') return
      void checkEngines(latest.current, { signal: controller.signal })
    }
    // Answers outlive the page: an old one is asked for again on opening.
    look()
    window.addEventListener('focus', look)
    document.addEventListener('visibilitychange', look)
    return () => {
      controller.abort()
      window.removeEventListener('focus', look)
      document.removeEventListener('visibilitychange', look)
    }
  }, [])
  useEffect(() => {
    latest.current = others
    // An edit or a new engine; a rename or a pin is no reason to ask again.
    if (document.visibilityState === 'hidden') return
    void checkEngines(others, { again: 'never', signal: leaving.current })
  }, [others])
}

/** Settings › Engines: every engine this browser knows, and how it is doing. */
export function EnginesTab({ onClose }: { onClose?: () => void }) {
  const choices = useEngineChoices(useHomeAddress())
  const currentId = bootEngineId()
  const connection = useEngineConnection(true)
  const statusOf = useEngineStatus()
  const [adding, setAdding] = useState(false)
  const [renaming, setRenaming] = useState<EngineChoice | null>(null)
  const [editing, setEditing] = useState<EngineEditing | null>(null)
  const [removing, setRemoving] = useState<EngineChoice | null>(null)
  const [refused, setRefused] = useState(false)
  const [announced, setAnnounced] = useState('')

  useChecks(
    useMemo(
      () => choices.filter((c) => c.id !== currentId),
      [choices, currentId],
    ),
  )

  const change = (choice: EngineChoice, next: EngineChange) =>
    setRefused(!changeEngine(choice.id, next))

  /** Edited since this tab connected to it, here or in another tab. */
  const outdated = (choice: EngineChoice): boolean => {
    const used = connectedEngine()
    return (
      choice.id === currentId &&
      choice.saved !== undefined &&
      used?.id === choice.id &&
      editedElsewhere(used, choice.saved)
    )
  }

  const stateOf = (choice: EngineChoice): RowState => {
    if (choice.id !== currentId) return rowState(choice, statusOf(choice))
    if (outdated(choice)) {
      return {
        text: 'Changed',
        message:
          'This tab still uses an earlier address, token or namespace. Reload it to use what is saved now.',
      }
    }
    return {
      text: connectionStatusLabel(connection.state),
      failed: connection.state === 'failed',
    }
  }

  /** Onto the saved address. Another address is asked about first. */
  const reload = (choice: EngineChoice) => {
    if (choice.saved && mayStay(choice.saved)) {
      reloadEngine(choice.name)
      return
    }
    onClose?.()
    void switchEngine(choice)
  }

  const checkNow = async (choice: EngineChoice) => {
    const within = () =>
      document.querySelector(`[data-engine="${CSS.escape(choice.id)}"]`)
    const focused = within()?.contains(document.activeElement)
    setAnnounced(`Checking ${choice.name}`)
    await checkEngines([choice], { again: 'now' })
    setAnnounced(
      `${choice.name}: ${rowState(choice, engineStatus(choice)).text}`,
    )
    // "Try again" goes with the problem: keep the keyboard in the row.
    requestAnimationFrame(() => {
      const row = within()
      if (!focused || !row || row.contains(document.activeElement)) return
      if (document.activeElement !== document.body) return
      row.querySelector<HTMLElement>('[data-engine-more]')?.focus()
    })
  }

  return (
    <SettingsPageBody>
      <SettingsSection
        title="Your engines"
        description="This list is kept in this browser."
        action={
          <Button type="button" size="sm" onClick={() => setAdding(true)}>
            <Plus data-icon="inline-start" aria-hidden />
            Add engine
          </Button>
        }
      >
        {refused ? (
          <p role="alert" className="text-sm text-destructive-ink">
            {NOT_SAVED}
          </p>
        ) : null}
        {choices.some((c) => c.id === currentId) ? null : (
          <p className="text-sm text-pretty text-muted-foreground">
            This tab is still on {connectedEngine()?.name ?? 'an engine'}, which
            is no longer in the list. Open another engine to leave it.
          </p>
        )}
        <SettingsList aria-label="Engines">
          {choices.map((choice) => (
            <EngineRow
              key={choice.id}
              choice={choice}
              current={choice.id === currentId}
              state={stateOf(choice)}
              onReload={outdated(choice) ? () => reload(choice) : undefined}
              onOpen={() => {
                // The switch shows over the workspace, and ends there.
                onClose?.()
                void switchEngine(choice)
              }}
              onCheck={() => void checkNow(choice)}
              onChange={(next) => change(choice, next)}
              onRename={() => setRenaming(choice)}
              onEdit={(field) => {
                if (choice.saved) setEditing({ engine: choice.saved, field })
              }}
              onRemove={() => setRemoving(choice)}
            />
          ))}
        </SettingsList>
        {choices.length === 1 ? (
          <Empty>
            <EmptyHeader>
              <EmptyTitle>No other engine yet</EmptyTitle>
              <EmptyDescription>
                Add one to work on another machine, or on iii Cloud, from this
                page.
              </EmptyDescription>
            </EmptyHeader>
          </Empty>
        ) : null}
        <p role="status" className="sr-only">
          {announced}
        </p>
      </SettingsSection>
      <AddEngineDialog
        open={adding}
        onOpenChange={setAdding}
        onSwitch={onClose}
      />
      <RenameEngineDialog engine={renaming} onClose={() => setRenaming(null)} />
      <EditEngineDialog
        editing={editing}
        currentId={currentId}
        onSwitch={onClose}
        onClose={() => setEditing(null)}
      />
      <RemoveEngineDialog
        engine={removing}
        current={removing?.id === currentId}
        onClose={() => setRemoving(null)}
        onRemoved={(engine) => {
          if (engine.id === currentId) onClose?.()
          return forgetEngine(engine, choices)
        }}
      />
    </SettingsPageBody>
  )
}
