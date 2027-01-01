import { useState } from 'react'
import { Input } from '@/components/shadcn/input'
import { Switch } from '@/components/shadcn/switch'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { errText } from '@/lib/errors'
import {
  DEVICE_NAME_MAX,
  describeBrowser,
  saveDeviceName,
  sentFromText,
  useDeviceName,
} from '@/lib/sent-from'
import { SettingsRow } from '../components/primitives'
import {
  DEVICE_NAME_TITLE,
  GENERAL_ANCHOR,
  TELL_DEVICE_TITLE,
} from '../lib/general-settings-index'

/**
 * Settings › Chat: whether agents are told which device a message was written
 * on (one switch for every device, `tell_device` of the harness's chat
 * settings), and what this device is called (kept in this browser). Hidden on
 * a harness without the setting, which tells its agents nothing.
 */
export function MessageDeviceRows() {
  const { tellDevice, setTellDevice } = useChatSettings()
  const name = useDeviceName()
  const [refusal, setRefusal] = useState<string | null>(null)
  if (tellDevice === null) return null

  const here = sentFromText(describeBrowser(navigator, name))
  const change = (on: boolean) => {
    setRefusal(null)
    setTellDevice(on).catch((err: unknown) =>
      setRefusal(`Not saved: ${errText(err)}`),
    )
  }

  return (
    <>
      <SettingsRow
        id={GENERAL_ANCHOR.tellDevice}
        label={TELL_DEVICE_TITLE}
        description={
          refusal ??
          'So that "here" means the device you write on. Goes to the model with your message, from all your devices.'
        }
        control={
          <Switch
            aria-label={TELL_DEVICE_TITLE}
            checked={tellDevice}
            onCheckedChange={(checked) => change(checked === true)}
          />
        }
      />
      {tellDevice ? (
        <SettingsRow
          id={GENERAL_ANCHOR.deviceName}
          label={DEVICE_NAME_TITLE}
          description={
            name
              ? `Agents read: ${here}`
              : `This is: ${here}. Give it a name, so that agents can tell your devices apart.`
          }
          control={
            <Input
              // A name saved in another tab starts the field anew.
              key={name}
              aria-label={DEVICE_NAME_TITLE}
              placeholder="Name this device"
              defaultValue={name}
              maxLength={DEVICE_NAME_MAX}
              className="w-56"
              onBlur={(event) => saveDeviceName(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter' && !event.nativeEvent.isComposing)
                  event.currentTarget.blur()
              }}
            />
          }
        />
      ) : null}
    </>
  )
}
