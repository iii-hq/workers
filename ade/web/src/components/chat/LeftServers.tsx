import { type ReactNode, useCallback, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/ui/Checkbox'
import { StatusPanel } from '@/components/ui/StatusPanel'
import {
  listServers,
  type RunningServer,
  stopServer,
} from '@/lib/backend/servers'
import { getChatCapabilities } from '@/lib/chat-capabilities'
import { errText } from '@/lib/errors'
import { programName, programsOf, serversStillRun } from '@/lib/server-rows'
import type { Conversation } from '@/types/chat'
import { collectSubagentDescendants } from './active-subagents'

/** What goes on after its chat is out of sight. */
interface Left {
  chat: string
  gone: 'archived' | 'deleted'
  servers: readonly RunningServer[]
  error?: string
}

/** The servers of a chat and its sub-agents; none where they can't be read. */
async function serversOf(
  chatId: string,
  conversations: readonly Conversation[],
): Promise<RunningServer[]> {
  if (!getChatCapabilities().servers) return []
  const family = new Set([
    chatId,
    ...collectSubagentDescendants(conversations, chatId).descendants.map(
      ({ conversation }) => conversation.id,
    ),
  ])
  const answer = await listServers(false).catch(() => null)
  return (answer?.servers ?? []).filter(
    ({ session_id }) => session_id !== undefined && family.has(session_id),
  )
}

/** Without a question of their own: the others end nothing but themselves. */
const canStopHere = (server: RunningServer) =>
  server.can_stop && !server.ask_first

/** Stops them one after the other; the ones left over, and why. */
async function stopAll(
  servers: readonly RunningServer[],
): Promise<Pick<Left, 'servers' | 'error'>> {
  const left: RunningServer[] = []
  let error: string | undefined
  for (const server of servers) {
    try {
      if (canStopHere(server)) await stopServer(server.id)
      else left.push(server)
    } catch (err) {
      left.push(server)
      error = `Couldn't stop ${server.name} on ${server.port}: ${errText(err)}`
    }
  }
  return { servers: left, error }
}

const names = (servers: readonly RunningServer[]) =>
  programsOf(servers).map(programName).join(', ')

/**
 * What happens to a chat's servers when it leaves the list: they run on, and
 * the person is told, with a way to stop them.
 */
export function useLeftServers(conversations: readonly Conversation[]): {
  afterArchive: (chatId: string) => void
  /** Read them for the question before a delete; undefined: no question. */
  lookBeforeDelete: (chatId: string | undefined) => void
  /** Stop them too, if the tick is still set. */
  afterDelete: (title: string) => void
  /** The part of that question about them. */
  ofDeleted: ReactNode
  notice: ReactNode
} {
  const [left, setLeft] = useState<Left | null>(null)
  const [asked, setAsked] = useState<readonly RunningServer[]>([])
  const [stopToo, setStopToo] = useState(true)
  const [stopping, setStopping] = useState(false)
  const latest = useRef({ conversations, asked, stopToo })
  latest.current = { conversations, asked, stopToo }
  const looking = useRef<{ chat?: string; found: Promise<RunningServer[]> }>({
    found: Promise.resolve([]),
  })

  const afterArchive = useCallback((chatId: string) => {
    const { conversations: chats } = latest.current
    const chat = chats.find(({ id }) => id === chatId)?.title ?? ''
    void serversOf(chatId, chats).then((servers) => {
      if (servers.length > 0) setLeft({ chat, gone: 'archived', servers })
    })
  }, [])

  const lookBeforeDelete = useCallback((chatId: string | undefined) => {
    if (chatId === undefined) {
      looking.current.chat = undefined
      return
    }
    setAsked([])
    setStopToo(true)
    const found = serversOf(chatId, latest.current.conversations)
    looking.current = { chat: chatId, found }
    void found.then((servers) => {
      if (looking.current.chat === chatId) setAsked(servers)
    })
  }, [])

  const afterDelete = useCallback((chat: string) => {
    const { asked: servers, stopToo: stop } = latest.current
    if (servers.length === 0) {
      // Confirmed before they were read, so nobody was asked about them.
      void looking.current.found.then((late) => {
        if (late.length > 0) setLeft({ chat, gone: 'deleted', servers: late })
      })
      return
    }
    if (!stop || !servers.some(canStopHere)) return
    void stopAll(servers.filter(canStopHere)).then((rest) => {
      if (rest.servers.length > 0) setLeft({ chat, gone: 'deleted', ...rest })
    })
  }, [])

  const stopLeft = async () => {
    if (!left || stopping) return
    setStopping(true)
    const rest = await stopAll(left.servers)
    setStopping(false)
    setLeft(rest.servers.length > 0 ? { ...left, ...rest } : null)
  }

  return {
    afterArchive,
    lookBeforeDelete,
    afterDelete,
    ofDeleted:
      asked.length > 0 ? (
        <div className="flex flex-col gap-2 text-sm">
          <p>
            {serversStillRun(programsOf(asked).length)}: {names(asked)}
          </p>
          {asked.some(canStopHere) ? (
            <Checkbox
              checked={stopToo}
              onChange={(event) => setStopToo(event.target.checked)}
              label={
                programsOf(asked).length === 1 ? 'Stop it too' : 'Stop them too'
              }
            />
          ) : null}
        </div>
      ) : null,
    notice: left ? (
      <StatusPanel
        variant={left.error ? 'alert' : 'info'}
        role={left.error ? 'alert' : 'status'}
        headline={serversStillRun(programsOf(left.servers).length)}
        detail={[
          `${names(left.servers)}, from “${left.chat}”, which was ${left.gone}.`,
          left.error,
        ]
          .filter(Boolean)
          .join(' ')}
        action={
          <div className="flex gap-1">
            {left.servers.some(canStopHere) ? (
              <Button
                variant="secondary"
                size="sm"
                disabled={stopping}
                onClick={() => void stopLeft()}
              >
                {stopping ? 'Stopping…' : 'Stop'}
              </Button>
            ) : null}
            <Button variant="ghost" size="sm" onClick={() => setLeft(null)}>
              Dismiss
            </Button>
          </div>
        }
      />
    ) : null,
  }
}
