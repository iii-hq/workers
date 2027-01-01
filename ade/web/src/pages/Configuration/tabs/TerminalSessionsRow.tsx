import { useRef, useState } from 'react'
import { Switch } from '@/components/shadcn/switch'
import { errText } from '@/lib/errors'
import {
  askAboutTerminalSessions,
  useTerminalSessions,
} from '@/lib/terminal-sessions'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const TITLE = 'New Claude Code sessions'

/**
 * Settings › Chat › "New Claude Code sessions": the way back from the
 * notice's "Stop asking about new sessions". Renders only where
 * provider-claude-code finds the sessions.
 */
export function TerminalSessionsRow() {
  const { ask } = useTerminalSessions()
  const [refusal, setRefusal] = useState<string | null>(null)
  /** Only the latest change says that it was not saved. */
  const latest = useRef(0)
  if (ask === null) return null
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.terminalSessions}
      label={TITLE}
      description={
        refusal ??
        'When one starts in a terminal, ask whether to continue it here.'
      }
      control={
        <Switch
          aria-label={TITLE}
          checked={ask}
          onCheckedChange={(next) => {
            const change = ++latest.current
            setRefusal(null)
            askAboutTerminalSessions(next).catch((error: unknown) => {
              if (change !== latest.current) return
              setRefusal(`Not saved: ${errText(error)}`)
            })
          }}
        />
      }
    />
  )
}
