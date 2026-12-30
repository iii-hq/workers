import { useId, useMemo } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { useSetInBar } from '@/hooks/use-message-bar'
import { barId, isInBar, useMessageBar } from '@/lib/message-bar'
import { useExtComposerControls } from '@/lib/ui-slots'
import { JUDGE_CONTROL_ID } from './JudgeSetupPill'

const OWN_BUTTONS = [
  { id: JUDGE_CONTROL_ID, label: 'Decision model' },
  { id: 'agent', label: 'Agent' },
  { id: 'memory', label: 'Memory' },
  { id: 'agent-options', label: 'Mode' },
  { id: 'permissions', label: 'Permissions' },
] as const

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
        {buttons.map(({ id, label }) => (
          <li key={id}>
            <label
              htmlFor={`${prefix}-${id}`}
              className="flex min-h-9 cursor-pointer items-center justify-between gap-4 rounded-md px-2 text-sm text-ink hover:bg-surface-hover pointer-coarse:min-h-11 pointer-coarse:text-base"
            >
              {label}
              <Switch
                id={`${prefix}-${id}`}
                checked={isInBar(bar, id)}
                onCheckedChange={(inBar) => set(id, inBar)}
              />
            </label>
          </li>
        ))}
      </ul>
      {failed ? (
        <p role="alert" className="px-2 pt-1 text-xs text-warn">
          Couldn’t save it on the engine. It stays this way in this browser.
        </p>
      ) : null}
    </>
  )
}
