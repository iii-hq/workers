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
import { errText, isFunctionNotFound } from '@/lib/errors'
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
  /** Why nobody knows whether any run: `servers` is empty then. */
  unknown?: string
}
type Rest = Pick<Left, 'servers' | 'error' | 'unknown'>

/** What was found, or why it could not be looked. */
type Look = Pick<Left, 'servers' | 'unknown'>

const NOT_CHECKED = 'Running servers could not be checked'

/**
 * The servers of a chat and its sub-agents. Where the IDE worker isn't there,
 * or can't read ports, there are none to speak of: the console shows none of
 * them anywhere.
 */
async function serversOf(
  chatId: string,
  conversations: readonly Conversation[],
): Promise<Look> {
  if (!getChatCapabilities().servers) return { servers: [] }
  const family = new Set([
    chatId,
    ...collectSubagentDescendants(conversations, chatId).descendants.map(
      ({ conversation }) => conversation.id,
    ),
  ])
  try {
    const { servers } = await listServers(false)
    return {
      servers: servers.filter(
        ({ session_id }) => session_id !== undefined && family.has(session_id),
      ),
    }
  } catch (err) {
    // It left since this page looked what the engine has.
    if (isFunctionNotFound(err)) return { servers: [] }
    return { servers: [], unknown: errText(err).replace(/\.$/, '') }
  }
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
  /** What the question says; nothing until it was looked. */
  const [asked, setAsked] = useState<Look | null>(null)
  const [stopToo, setStopToo] = useState(true)
  const latest = useRef({ conversations, asked, stopToo })
  latest.current = { conversations, asked, stopToo }
  const looking = useRef<{
    chat?: string
    found: Promise<Look>
    deleting?: boolean
  }>({ found: Promise.resolve({ servers: [] }) })

  /** One notice for each chat; one with nothing to say goes. */
  const say = useCallback((entry: Left) => {
    setLeft((current) => [
      ...current.filter(({ chatId }) => chatId !== entry.chatId),
      ...(entry.servers.length > 0 || entry.unknown ? [entry] : []),
    ])
  }, [])

  const afterArchive = useCallback(
    (chatId: string) => {
      const { conversations: chats } = latest.current
      const chat = chats.find(({ id }) => id === chatId)?.title ?? ''
      void serversOf(chatId, chats).then((found) =>
        say({ chatId, chat, gone: 'archived', ...found }),
      )
    },
    [say],
  )

  const lookBeforeDelete = useCallback((chatId: string | undefined) => {
    if (chatId === undefined) {
      looking.current.chat = undefined
      return
    }
    setAsked(null)
    setStopToo(true)
    const found = serversOf(chatId, latest.current.conversations)
    looking.current = { chat: chatId, found }
    void found.then((look) => {
      const { chat, deleting } = looking.current
      if (chat === chatId && !deleting) setAsked(look)
    })
  }, [])

  const atDelete = useCallback(
    ({ id: chatId, title: chat }: Pick<Conversation, 'id' | 'title'>) => {
      const { asked: question, stopToo: stop } = latest.current
      const look = looking.current
      look.deleting = true
      const tell = (rest: Rest) =>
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
        // Confirmed before it was looked, so nobody was asked about them.
        if (!question) {
          void look.found.then(tell)
          return
        }
        const stoppable = question.servers.filter(canStopHere)
        // The tick may have been taken away while the chat was deleted.
        if (stop && latest.current.stopToo && stoppable.length > 0)
          void stopAll(stoppable).then(tell)
      }
    },
    [say],
  )

  return {
    afterArchive,
    lookBeforeDelete,
    atDelete,
    ofDeleted: asked ? (
      <OfDeleted look={asked} stopToo={stopToo} onStopToo={setStopToo} />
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

/** What the question before a delete says of the chat's servers. */
function OfDeleted({
  look: { servers, unknown },
  stopToo,
  onStopToo,
}: {
  look: Look
  stopToo: boolean
  onStopToo: (stop: boolean) => void
}) {
  // It is no reason against deleting the chat: any that run go on.
  if (unknown)
    return (
      <p className="text-sm">
        {NOT_CHECKED}: {unknown}. Any that run go on.
      </p>
    )
  if (servers.length === 0) return null
  const count = programsOf(servers).length
  return (
    <div className="flex flex-col gap-2 text-sm">
      <p>
        {serversStillRun(count)}: {names(servers)}
      </p>
      {servers.some(canStopHere) ? (
        <Checkbox
          checked={stopToo}
          onChange={(event) => onStopToo(event.target.checked)}
          label={count === 1 ? 'Stop it too' : 'Stop them too'}
        />
      ) : null}
    </div>
  )
}

/** The servers of one chat, with a way to stop them. */
function LeftNotice({
  left: { chat, gone, servers, error, unknown },
  onChange,
}: {
  left: Left
  onChange: (rest: Rest) => void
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
      variant={error ? 'alert' : unknown ? 'warn' : 'info'}
      role={error ? 'alert' : 'status'}
      headline={
        unknown ? NOT_CHECKED : serversStillRun(programsOf(servers).length)
      }
      detail={
        unknown
          ? `Any that “${chat}” started go on after it was ${gone}: ${unknown}.`
          : [`${names(servers)}, from “${chat}”, which was ${gone}.`, error]
              .filter(Boolean)
              .join(' ')
      }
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
            onClick={() => onChange({ servers: [], unknown: undefined })}
          >
            Dismiss
          </Button>
        </div>
      }
    />
  )
}
