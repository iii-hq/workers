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
import { samePlace } from '@/lib/running-servers'
import {
  portsText,
  programName,
  programsOf,
  serversStillRun,
} from '@/lib/server-rows'
import type { Conversation } from '@/types/chat'
import { collectSubagentDescendants } from './active-subagents'

/** What goes on after its chat is out of sight. */
interface Left {
  chatId: string
  /** Its title. */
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

/** Which of them run now, also those that started again meanwhile. */
async function stillThere(
  servers: readonly RunningServer[],
): Promise<RunningServer[]> {
  const now = await listServers(false)
  return now.servers.filter((server) =>
    servers.some(
      (before) =>
        before.id === server.id ||
        (before.name === server.name && samePlace(before, server)),
    ),
  )
}

/** Stops them one after the other; the ones that still run then, and why. */
async function stopAll(
  servers: readonly RunningServer[],
): Promise<Pick<Left, 'servers' | 'error'>> {
  let error: string | undefined
  try {
    for (const server of (await stillThere(servers)).filter(canStopHere))
      await stopServer(server.id).catch((err) => {
        error = `Couldn't stop ${server.name} on ${server.port}: ${errText(err)}`
      })
    const left = await stillThere(servers)
    const again = left.filter(canStopHere)
    if (again.length > 0) error ??= `${names(again)} started again.`
    return { servers: left, error }
  } catch (err) {
    return {
      servers,
      error: error ?? `Couldn't look what still runs: ${errText(err)}`,
    }
  }
}

/** "vite on 5173", and which other ports a stop ends. */
function names(servers: readonly RunningServer[]): string {
  const shown = new Set(servers.map(({ port }) => port))
  return programsOf(servers)
    .map((program) => {
      const more = program.servers
        .flatMap(({ also_ends = [] }) => also_ends)
        .filter((port) => !shown.has(port))
      return more.length > 0
        ? `${programName(program)} (a stop ends ${portsText(more)} too)`
        : programName(program)
    })
    .join(', ')
}

/**
 * What happens to a chat's servers when it leaves the list: they run on, and
 * the person is told, with a way to stop them.
 */
export function useLeftServers(conversations: readonly Conversation[]): {
  afterArchive: (chatId: string) => void
  /** Read them for the question before a delete; undefined: no question. */
  lookBeforeDelete: (chatId: string | undefined) => void
  /**
   * At the click on Delete: what to do once the chat is gone. Only what the
   * question had by then, with its tick, is stopped. The question stays as it
   * is meanwhile, and gets what was found since when the chat isn't deleted.
   */
  atDelete: (
    chat: Pick<Conversation, 'id' | 'title'>,
  ) => (deleted: boolean) => void
  /** The part of that question about them. */
  ofDeleted: ReactNode
  notice: ReactNode
} {
  const [left, setLeft] = useState<readonly Left[]>([])
  const [asked, setAsked] = useState<readonly RunningServer[]>([])
  const [stopToo, setStopToo] = useState(true)
  const latest = useRef({ conversations, asked, stopToo })
  latest.current = { conversations, asked, stopToo }
  const looking = useRef<{
    chat?: string
    found: Promise<RunningServer[]>
    deleting?: boolean
  }>({ found: Promise.resolve([]) })

  /** One notice for each chat; one without servers goes. */
  const say = useCallback((entry: Left) => {
    setLeft((current) => [
      ...current.filter(({ chatId }) => chatId !== entry.chatId),
      ...(entry.servers.length > 0 ? [entry] : []),
    ])
  }, [])

  const afterArchive = useCallback(
    (chatId: string) => {
      const { conversations: chats } = latest.current
      const chat = chats.find(({ id }) => id === chatId)?.title ?? ''
      void serversOf(chatId, chats).then((servers) =>
        say({ chatId, chat, gone: 'archived', servers }),
      )
    },
    [say],
  )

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
      const { chat, deleting } = looking.current
      if (chat === chatId && !deleting) setAsked(servers)
    })
  }, [])

  const atDelete = useCallback(
    ({ id: chatId, title: chat }: Pick<Conversation, 'id' | 'title'>) => {
      const { asked: servers, stopToo: stop } = latest.current
      const look = looking.current
      look.deleting = true
      const tell = (rest: Pick<Left, 'servers' | 'error'>) =>
        say({ chatId, chat, gone: 'deleted', ...rest })
      return (deleted: boolean) => {
        if (!deleted) {
          look.deleting = false
          void look.found.then((found) => {
            if (looking.current === look && look.chat && !look.deleting)
              setAsked(found)
          })
          return
        }
        // Confirmed before they were read, so nobody was asked about them.
        if (servers.length === 0)
          void look.found.then((late) => tell({ servers: late }))
        // The tick may have been taken away while the chat was deleted.
        else if (stop && latest.current.stopToo && servers.some(canStopHere))
          void stopAll(servers.filter(canStopHere)).then(tell)
      }
    },
    [say],
  )

  return {
    afterArchive,
    lookBeforeDelete,
    atDelete,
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
    notice: left.map((entry) => (
      <LeftNotice
        key={entry.chatId}
        left={entry}
        onChange={(rest) => say({ ...entry, ...rest })}
      />
    )),
  }
}

/** The servers of one chat, with a way to stop them. */
function LeftNotice({
  left: { chat, gone, servers, error },
  onChange,
}: {
  left: Left
  onChange: (rest: Pick<Left, 'servers' | 'error'>) => void
}) {
  const [stopping, setStopping] = useState(false)
  const stop = async () => {
    if (stopping) return
    setStopping(true)
    const rest = await stopAll(servers)
    setStopping(false)
    onChange(rest)
  }
  return (
    <StatusPanel
      variant={error ? 'alert' : 'info'}
      role={error ? 'alert' : 'status'}
      headline={serversStillRun(programsOf(servers).length)}
      detail={[`${names(servers)}, from “${chat}”, which was ${gone}.`, error]
        .filter(Boolean)
        .join(' ')}
      action={
        <div className="flex gap-1">
          {servers.some(canStopHere) ? (
            <Button
              variant="secondary"
              size="sm"
              disabled={stopping}
              onClick={() => void stop()}
            >
              {stopping ? 'Stopping…' : 'Stop'}
            </Button>
          ) : null}
          <Button
            variant="ghost"
            size="sm"
            onClick={() => onChange({ servers: [] })}
          >
            Dismiss
          </Button>
        </div>
      }
    />
  )
}
