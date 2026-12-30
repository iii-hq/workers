import { LookSketch } from '@/components/chat/model-picker/looks/LookSketch'
import { useChoosePickerLook } from '@/hooks/use-model-picker-look'
import { PICKER_LOOKS, usePickerLook } from '@/lib/model-picker-look'
import { cn } from '@/lib/utils'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** How the model picker looks, each with a small picture. */
export function ModelPickerRow() {
  const look = usePickerLook()
  const { choose, failed } = useChoosePickerLook()
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.modelPicker}
      label="Model picker"
      description={
        failed ? (
          <span role="alert">
            Couldn’t save it on the engine. It stays this way in this browser.
          </span>
        ) : (
          PICKER_LOOKS.find(({ id }) => id === look)?.description
        )
      }
      control={
        <fieldset aria-label="Model picker" className="flex gap-4">
          {PICKER_LOOKS.map(({ id, title }) => (
            <label
              key={id}
              className={cn(
                'group flex cursor-pointer flex-col items-center gap-1.5 rounded-sm text-sm has-focus-visible:outline-2 has-focus-visible:outline-ring has-focus-visible:outline-offset-4',
                id === look
                  ? 'font-medium text-ink'
                  : 'text-ink-faint hover:text-ink',
              )}
            >
              <input
                type="radio"
                name="model-picker-look"
                value={id}
                checked={id === look}
                onChange={() => choose(id)}
                className="sr-only"
              />
              <LookSketch look={id} />
              {title}
            </label>
          ))}
        </fieldset>
      }
    />
  )
}
