import { useEffect, useRef } from 'react'
import { useClockValue } from '@/hooks/use-clock-value'
import { isChildSession } from '@/lib/archive-calls'
import { requestCustomSnooze } from '@/lib/custom-snooze-request'
import { resolveSnoozePresets } from '@/lib/snooze-times'
import type { Conversation } from '@/types/chat'
import type { PageCommandsApi } from '@/types/injectable-ui'
import { snoozeAsPicked } from './SnoozeMenu'
import type { SnoozeActions } from './use-snooze-actions'

const KEYWORDS = ['snooze', 'later', 'sleep', 'remind', 'hide']

/** The open chat's snooze in the palette: its times, or "Wake chat now". */
export function useSnoozeCommands({
  commands,
  snooze,
  chat,
  asleep,
}: {
  commands: PageCommandsApi | undefined
  snooze: SnoozeActions
  chat: Pick<
    Conversation,
    'id' | 'draft' | 'parentId' | 'sessionMetadata' | 'needsYou'
  > | null
  asleep: boolean
}) {
  const latest = useRef({ snooze, chat, asleep })
  useEffect(() => {
    latest.current = { snooze, chat, asleep }
  })
  // By their words alone ("This evening" goes at six), so once or twice a day.
  const words = useClockValue((now) =>
    JSON.stringify(
      resolveSnoozePresets(new Date(now)).map(({ id, label }) => [id, label]),
    ),
  )
  const { available } = snooze
  useEffect(() => {
    if (!available || !commands) return
    const main = () => {
      const { chat } = latest.current
      return chat && !chat.draft && !isChildSession(chat) ? chat : null
    }
    const canSnooze = () => {
      const chat = main()
      return (
        chat !== null && !latest.current.asleep && chat.needsYou !== 'approval'
      )
    }
    const put = (to: { until?: number } | null) => {
      const chat = main()
      if (chat && to) latest.current.snooze.snooze([chat.id], to)
    }
    return commands.register([
      ...(JSON.parse(words) as [string, string][]).map(([id, label]) => ({
        id: `snooze-${id}`,
        title: `Snooze chat: ${label}`,
        detail: 'Put this chat aside until then',
        keywords: KEYWORDS,
        enabled: canSnooze,
        // Worked out as it is picked: the palette can stand open for long.
        run: () => put(snoozeAsPicked(resolveSnoozePresets(new Date()), id)),
      })),
      {
        id: 'snooze-custom',
        title: 'Snooze chat: Custom…',
        detail: 'Choose a day and a time',
        keywords: KEYWORDS,
        enabled: canSnooze,
        run: () =>
          void requestCustomSnooze().then(
            (custom) => custom && put({ until: custom.until }),
          ),
      },
      {
        id: 'wake',
        title: 'Wake chat now',
        detail: 'Bring this chat back to the list',
        keywords: KEYWORDS,
        enabled: () => main() !== null && latest.current.asleep,
        run: () => {
          const chat = main()
          if (chat) latest.current.snooze.wake([chat.id])
        },
      },
    ])
  }, [available, commands, words])
}
