/**
 * From T3 Code (apps/web/src/components/settings/NotificationSettings.tsx and
 * SettingsPanels.tsx at 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT:
 * see ade/NOTICE.
 *
 * Changed for iii: the console's rows and stores, chats instead of threads; it
 * also says when the browser takes the permission away later; the names in a
 * notice are a choice.
 */
import { useState } from 'react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import { unlockCompletionBell } from '@/lib/completion-bell'
import {
  type NoticePermission,
  requestNoticePermission,
  useNoticePermission,
} from '@/lib/notices/permission'
import {
  hasDesktopNotifications,
  hasNotificationSound,
  NOTIFICATION_MODE_LABELS,
  type NotificationMode,
  updateNoticeSettings,
  useNoticeSettings,
} from '@/lib/notices/settings'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const MODES = Object.entries(NOTIFICATION_MODE_LABELS).map(
  ([value, label]) => ({ value: value as NotificationMode, label }),
)

/** Why the browser shows none, and what to do about it. */
const REFUSED: Record<Exclude<NoticePermission, 'granted'>, string> = {
  unsupported:
    'Notifications need a supported browser over HTTPS. Sound only is still available.',
  unavailable:
    'Notifications are unavailable in this browser. Sound only is still available.',
  denied:
    'Allow notifications in your browser or system settings, then choose this option again. Sound only is still available.',
  default:
    'Allow notifications when your browser asks, then choose this option again. Sound only is still available.',
}
/** They were allowed when `mode` was chosen, and it is what still holds. */
function lost(mode: NotificationMode, permission: NoticePermission): string {
  const why =
    permission === 'denied' || permission === 'default'
      ? 'Your browser no longer allows notifications from this page. Allow them in your browser or system settings, or choose this option again.'
      : 'Notifications are unavailable in this browser.'
  return hasNotificationSound(mode)
    ? `${why} The sound still works.`
    : `${why} You see notices only while the ADE is in front.`
}

export function NotificationSettings({
  chats,
  sent,
}: {
  /** The harness tells of chats. */
  chats: boolean
  /** Agents and programs can send the person something. */
  sent: boolean
}) {
  const { mode, onlyNeedsYou, showNames, showWords } = useNoticeSettings()
  const permission = useNoticePermission()
  const [refused, setRefused] = useState<NoticePermission | null>(null)
  const [requesting, setRequesting] = useState(false)

  const choose = async (value: NotificationMode) => {
    setRefused(null)
    if (hasNotificationSound(value)) void unlockCompletionBell()
    if (hasDesktopNotifications(value)) {
      setRequesting(true)
      const answer = await requestNoticePermission()
      setRequesting(false)
      if (answer !== 'granted') {
        setRefused(answer)
        return
      }
    }
    updateNoticeSettings({ mode: value })
  }

  const problem =
    refused !== null && refused !== 'granted' && permission !== 'granted'
      ? REFUSED[refused]
      : hasDesktopNotifications(mode) && permission !== 'granted'
        ? lost(mode, permission)
        : null

  return (
    <>
      <SettingsRow
        id={GENERAL_ANCHOR.chatNotices}
        label="Chat notifications"
        description={
          <span role={problem ? 'alert' : undefined}>
            {problem ??
              `${[
                chats &&
                  'When a chat finishes, fails, or needs input or approval.',
                sent && 'What agents and programs send you.',
              ]
                .filter(Boolean)
                .join(' ')} Applies to this device while the ADE is open.`}
          </span>
        }
        control={
          <Select
            value={mode}
            disabled={requesting}
            onValueChange={(value) => {
              if (value) void choose(value)
            }}
            items={MODES}
          >
            <SelectTrigger aria-label="Chat notifications" className="min-w-40">
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="end">
              {MODES.map(({ value, label }) => (
                <SelectItem key={value} value={value}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }
      />
      {chats ? (
        <SettingsRow
          id={GENERAL_ANCHOR.noticesOnlyNeedsYou}
          label="Only when a chat needs me"
          description="Approvals, questions and failures. Finished turns stay quiet."
          layout="inline"
          control={
            <Switch
              aria-label="Only when a chat needs me"
              checked={onlyNeedsYou}
              disabled={mode === 'off'}
              onCheckedChange={(checked) =>
                updateNoticeSettings({ onlyNeedsYou: checked })
              }
            />
          }
        />
      ) : null}
      {chats ? (
        <SettingsRow
          id={GENERAL_ANCHOR.noticesNames}
          label="Show chat names in system notifications"
          description="A locked screen shows them too. Inside the ADE a notification says which chat either way."
          layout="inline"
          control={
            <Switch
              aria-label="Show chat names in system notifications"
              checked={showNames}
              disabled={!hasDesktopNotifications(mode)}
              onCheckedChange={(checked) =>
                updateNoticeSettings({ showNames: checked })
              }
            />
          }
        />
      ) : null}
      {sent ? (
        <SettingsRow
          id={GENERAL_ANCHOR.noticesWords}
          label="Show what agents send in system notifications"
          description="A locked screen shows it too. Without this it says only that there is something for you."
          layout="inline"
          control={
            <Switch
              aria-label="Show what agents send in system notifications"
              checked={showWords}
              disabled={!hasDesktopNotifications(mode)}
              onCheckedChange={(checked) =>
                updateNoticeSettings({ showWords: checked })
              }
            />
          }
        />
      ) : null}
    </>
  )
}
