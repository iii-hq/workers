import { useId, useMemo } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { useSetInBar } from '@/hooks/use-message-bar'
import { barId, isInBar, OWN_BUTTON, useMessageBar } from '@/lib/message-bar'
import { useExtComposerControls } from '@/lib/ui-slots'
import { JUDGE_CONTROL_ID } from './JudgeSetupPill'

const OWN_BUTTONS = [
  { id: JUDGE_CONTROL_ID, label: 'Decision model' },
  { id: OWN_BUTTON.agent, label: 'Agent' },
  { id: OWN_BUTTON.memory, label: 'Memory' },
  { id: OWN_BUTTON.mode, label: 'Mode' },
  { id: OWN_BUTTON.permissions, label: 'Permissions' },
] as const

/** Said in the list, or switching it off looks broken: anything but iii asking
 *  first stays in sight (`permissionsStandOut` in both boxes). */
const PERMISSIONS_NOTE = 'Always shown while it isn’t Manual'

/** The buttons a person can take out of the box: ours, then workers' own. */
function useBarButtons() {
  const controls = useExtComposerControls()
  return useMemo(() => {
    const buttons = new Map<string, string>(
      OWN_BUTTONS.map(({ id, label }) => [id, label]),
    )
    // The others stand with the folder or the agent, not in the box.
    for (const { id, label, placement } of controls)
      if (placement !== 'project' && placement !== 'agent' && !buttons.has(id))
        buttons.set(id, label ?? id)
    return [...buttons].map(([id, label]) => ({ id: barId(id), label }))
  }, [controls])
}

/** Which buttons stand in the message box, each with a switch. */
export function MessageBarEditor() {
  const bar = useMessageBar()
  const { set, failed } = useSetInBar()
  const buttons = useBarButtons()
  // It can be open here and in Settings at once.
  const prefix = useId()
  return (
    <>
      <ul aria-label="Buttons in the message box">
        {buttons.map(({ id, label }) => {
          const note = id === OWN_BUTTON.permissions ? PERMISSIONS_NOTE : null
          const switchId = `${prefix}-${id}`
          return (
            <li key={id}>
              <label
                htmlFor={switchId}
                className="flex min-h-9 cursor-pointer items-center justify-between gap-4 rounded-md px-2 py-1 text-sm text-ink hover:bg-surface-hover pointer-coarse:min-h-11 pointer-coarse:text-base"
              >
                <span className="min-w-0">
                  {label}
                  {note ? (
                    <span
                      id={`${switchId}-note`}
                      className="block text-xs text-ink-faint pointer-coarse:text-sm"
                    >
                      {note}
                    </span>
                  ) : null}
                </span>
                <Switch
                  id={switchId}
                  aria-label={label}
                  aria-describedby={note ? `${switchId}-note` : undefined}
                  checked={isInBar(bar, id)}
                  onCheckedChange={(inBar) => set(id, inBar)}
                />
              </label>
            </li>
          )
        })}
      </ul>
      {failed ? (
        <p role="alert" className="px-2 pt-1 text-xs text-warn">
          Couldn’t save it on the engine. It stays this way in this browser.
        </p>
      ) : null}
    </>
  )
}
