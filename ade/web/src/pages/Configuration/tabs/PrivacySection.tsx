import { useId } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { Textarea } from '@/components/shadcn/textarea'
import {
  MIN_WORD_LENGTH,
  saveBroadcastWords,
  setBroadcasting,
  useBroadcasting,
  useBroadcastUnsaved,
  useBroadcastWords,
} from '@/lib/broadcast/store'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** Settings › Privacy: broadcast mode and the person's own words for it. */
export function PrivacySection() {
  const broadcasting = useBroadcasting()
  const words = useBroadcastWords()
  const isUnsaved = useBroadcastUnsaved()
  const label = useId()
  return (
    <SettingsSection
      id={GENERAL_ANCHOR.privacy}
      title="Privacy"
      description="The ADE covers the emails, addresses and account names it shows until you point at them."
    >
      <SettingsList>
        <SettingsRow
          id={GENERAL_ANCHOR.broadcast}
          label="Broadcast mode"
          description="For a stream or a shared screen. Hides emails, phone numbers, IP addresses, keys, passwords and amounts of money it finds in chats, code, tool output and worker pages, and blanks every picture, terminal and embedded page. Pointing at them doesn't show them. It looks for patterns, so it will miss some, and a reply shows a detail until enough of it is written. Copied and sent text stays as it is."
          layout="inline"
          control={
            <Switch
              aria-label="Broadcast mode"
              checked={broadcasting}
              onCheckedChange={setBroadcasting}
            />
          }
        />
        <SettingsRow
          id={GENERAL_ANCHOR.broadcastWords}
          label={<span id={label}>Also hide these</span>}
          description={`Names, clients, an address: one per line, ${MIN_WORD_LENGTH} letters or more. Kept in this browser.`}
          layout="stacked"
          control={
            <Textarea
              aria-labelledby={label}
              data-broadcast-field=""
              rows={3}
              spellCheck={false}
              autoComplete="off"
              value={words}
              placeholder={'Acme Ltd\n12 Example Street'}
              // Kept at every key: the shortcut may come right after.
              onChange={(event) =>
                saveBroadcastWords(event.currentTarget.value)
              }
            />
          }
        />
      </SettingsList>
      {isUnsaved ? (
        <p role="alert" className="text-sm text-alert">
          This browser didn’t store the last change. It counts in this tab until
          you reload it, and in no other one.
        </p>
      ) : null}
    </SettingsSection>
  )
}
