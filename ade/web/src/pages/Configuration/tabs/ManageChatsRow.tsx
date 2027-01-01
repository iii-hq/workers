import { useState } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { getDefaultBackend } from '@/lib/backend'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const TITLE = 'Let agents manage chats'

/**
 * Settings › Chat: whether an agent may work with chats that are neither its
 * own nor its sub-agents'. Only on a harness that has the setting.
 */
export function ManageChatsRow() {
  const { agentsManageChats, setAgentsManageChats } = useChatSettings(
    getDefaultBackend().id === 'real',
  )
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  if (agentsManageChats === null) return null

  const change = async (on: boolean) => {
    setSaving(true)
    setError(null)
    try {
      await setAgentsManageChats(on)
    } catch (err) {
      setError(`Not saved: ${err instanceof Error ? err.message : String(err)}`)
    } finally {
      setSaving(false)
    }
  }

  return (
    <SettingsRow
      id={GENERAL_ANCHOR.manageChats}
      label={TITLE}
      description="Off, an agent sends to, stops and archives only its own chat and the sub-agents it started. On, it may also do that with other chats and start new ones, as far as the permission mode lets it. Agents can read other chats either way, and messages between agents have rules of their own."
      meta={
        error ? (
          <span role="alert" className="text-destructive">
            {error}
          </span>
        ) : null
      }
      control={
        <Switch
          aria-label={TITLE}
          checked={agentsManageChats}
          disabled={saving}
          onCheckedChange={(checked) => void change(checked === true)}
        />
      }
    />
  )
}
