import { useCallback, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Switch } from '@/components/shadcn/switch'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import {
  loadCompletionBellEnabled,
  playCompletionBell,
  saveCompletionBellEnabled,
  subscribeCompletionBellPreference,
} from '@/lib/completion-bell'
import {
  loadUiSoundsEnabled,
  playUiSound,
  saveUiSoundsEnabled,
  subscribeUiSoundsPreference,
} from '@/lib/ui-sounds'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { NotificationSettings } from './NotificationSettings'
import { NotificationWays } from './NotificationWays'
import { PhoneNoticeRows } from './PhoneNoticeRows'

/**
 * Settings › Notifications: the notices of a harness that has them, else this
 * browser's own bell, and the sounds.
 */
export function NotificationsSection() {
  const realBackend = getDefaultBackend().id === 'real'
  const { notices, notifications, notificationWays } =
    useChatCapabilities(realBackend)
  const any = notices || notifications
  const { phoneNotices, setPhoneNotices } = useChatSettings(realBackend)
  const [completionBellEnabled, setCompletionBellEnabled] = useState(
    loadCompletionBellEnabled,
  )

  useEffect(
    () =>
      subscribeCompletionBellPreference(() => {
        setCompletionBellEnabled(loadCompletionBellEnabled())
      }),
    [],
  )

  const handleCompletionBellChange = useCallback((enabled: boolean) => {
    setCompletionBellEnabled(enabled)
    saveCompletionBellEnabled(enabled)
  }, [])

  const [uiSoundsEnabled, setUiSoundsEnabled] = useState(loadUiSoundsEnabled)

  useEffect(
    () =>
      subscribeUiSoundsPreference(() => {
        setUiSoundsEnabled(loadUiSoundsEnabled())
      }),
    [],
  )

  const handleUiSoundsChange = useCallback((enabled: boolean) => {
    setUiSoundsEnabled(enabled)
    saveUiSoundsEnabled(enabled)
    // Turning them on answers with the cue itself.
    if (enabled) playUiSound('switch')
  }, [])

  return (
    <SettingsSection
      id={GENERAL_ANCHOR.notifications}
      title="Notifications"
      description={
        notificationWays
          ? undefined
          : !any
            ? 'Sounds only. No browser permission needed.'
            : (phoneNotices?.phone ?? 'off') === 'off'
              ? 'With the ADE closed on every device, nothing arrives.'
              : undefined
      }
    >
      <SettingsList>
        {any ? (
          <>
            <NotificationSettings chats={notices} sent={notifications} />
            {notices && phoneNotices ? (
              <PhoneNoticeRows notices={phoneNotices} save={setPhoneNotices} />
            ) : null}
          </>
        ) : (
          <SettingsRow
            id={GENERAL_ANCHOR.completionBell}
            label="Completion bell"
            description="Rings when a chat finishes. Errors use a different tone."
            layout="inline"
            control={
              <Switch
                aria-label="Completion bell"
                checked={completionBellEnabled}
                onCheckedChange={handleCompletionBellChange}
              />
            }
          />
        )}
        <SettingsRow
          id={GENERAL_ANCHOR.uiSounds}
          label="Interface sounds"
          description="Soft sounds when you open or switch models."
          layout="inline"
          control={
            <Switch
              aria-label="Interface sounds"
              checked={uiSoundsEnabled}
              onCheckedChange={handleUiSoundsChange}
            />
          }
        />
        <SettingsRow
          id={GENERAL_ANCHOR.soundCheck}
          label="Sound check"
          description="Play the bell to test your sound."
          action={
            <Button
              type="button"
              variant="outline"
              onClick={() => void playCompletionBell('completed', true)}
            >
              Test bell
            </Button>
          }
        />
      </SettingsList>
      {notificationWays ? <NotificationWays /> : null}
    </SettingsSection>
  )
}
