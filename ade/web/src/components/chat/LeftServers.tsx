import { type ReactNode, useCallback, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/ui/Checkbox'
import { StatusPanel } from '@/components/ui/StatusPanel'
import {
  listServers,
  type RunningServer,
  stopServer,
} from '@/lib/backend/servers'
import { SIDE_CHAT_KEY, sideChatOf } from '@/lib/chat-aside'
import {
  getChatCapabilities,
  useKnownChatCapabilities,
} from '@/lib/chat-capabilities'
import { errorCode, errText, isFunctionNotFound } from '@/lib/errors'
import {
  conversationHarnessId,
  DEFAULT_HARNESS_ID,
  type HarnessCatalog,
  type HarnessEntry,
  harnessEntry,
  useHarnessCatalog,
} from '@/lib/harnesses'
import { samePlace } from '@/lib/running-servers'
import {
  portsText,
  programName,
  programsOf,
  serversStillRun,
} from '@/lib/server-rows'
import { getSession } from '@/lib/sessions/api'
import type { Conversation } from '@/types/chat'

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

/** The chat and all that a deletion takes with it: sub-agents and side chats. */
function familyOf(
  chatId: string,
  conversations: readonly Conversation[],
): Set<string> {
  const family = new Set([chatId])
  for (let before = 0; before < family.size; ) {
    before = family.size
    for (const chat of conversations) {
      // A side chat of a sub-agent has a copy of its parent link.
      const owner = sideChatOf(chat) ?? chat.parentId
      if (owner && family.has(owner)) family.add(chat.id)
    }
  }
  return family
}

/**
 * The harness besides iii that ends commands of its own with these chats. One
 * under a chat of the same harness is only its view: that ends nothing.
 */
function ownHarnessOf(
  chatId: string,
  conversations: readonly Conversation[],
  catalog: HarnessCatalog,
): HarnessEntry | undefined {
  const family = familyOf(chatId, conversations)
  const harnesses = new Map(
    conversations.map((chat) => [chat.id, conversationHarnessId(chat)]),
  )
  return conversations
    .filter(({ id, parentId = '' }) => {
      const own = harnesses.get(id)
      return (
        family.has(id) &&
        own !== DEFAULT_HARNESS_ID &&
        own !== harnesses.get(parentId)
      )
    })
    .map((chat) => harnessEntry(catalog, conversationHarnessId(chat)))
    .find(({ capabilities }) => capabilities.background)
}

/**
 * Whether a session goes with `chatId`: it is that chat, or a sub-agent or side
 * chat below it. The page's list is only the newest chats, so one that isn't in
 * it is read.
 */
function goesWith(
  chatId: string,
  conversations: readonly Conversation[],
): (sessionId: string) => Promise<boolean> {
  const listed = new Map(conversations.map((chat) => [chat.id, chat]))
  const reads = new Map<string, Promise<string | null>>()
  const readOwner = async (id: string): Promise<string | null> => {
    const meta = await getSession(id).catch((err) => {
      // Deleted: its server belongs to nobody any more.
      if (errorCode(err) === 'session/not_found') return null
      throw err
    })
    const { [SIDE_CHAT_KEY]: beside, parent_session_id: above } =
      meta?.metadata ?? {}
    const owner = beside || above
    return typeof owner === 'string' ? owner : null
  }
  const ownerOf = (id: string) => {
    const chat = listed.get(id)
    if (chat) return sideChatOf(chat) ?? chat.parentId
    const read = reads.get(id) ?? readOwner(id)
    reads.set(id, read)
    return read
  }
  return async (sessionId) => {
    const seen = new Set<string>()
    let id: string | null | undefined = sessionId
    while (id && id !== chatId && !seen.has(id)) {
      seen.add(id)
      id = await ownerOf(id)
    }
    return id === chatId
  }
}

/**
 * The servers of a chat, its sub-agents and side chats. Where the IDE worker isn't there,
 * or can't read ports, there are none to speak of: the console shows none of
 * them anywhere.
 */
async function serversOf(
  chatId: string,
  conversations: readonly Conversation[],
): Promise<Look> {
  if (!getChatCapabilities().servers) return { servers: [] }
  const isIts = goesWith(chatId, conversations)
  try {
    const { servers } = await listServers(false)
    const its = await Promise.all(
      servers.map(({ session_id }) => session_id && isIts(session_id)),
    )
    return { servers: servers.filter((_, at) => its[at]) }
  } catch (err) {
    // It left since this page looked what the engine has.
    if (isFunctionNotFound(err)) return { servers: [] }
    return { servers: [], unknown: errText(err).replace(/\.$/, '') }
  }
}

/** Without a question of their own: the others end nothing but themselves. */
const canStopHere = (server: RunningServer) =>
  server.can_stop && !server.ask_first

/**
 * Whether a deletion leaves the chat's background commands running, by what the
 * question said. They end only with a yes to all the servers it named; where
 * servers can't be listed at all it names none.
 */
const keepsJobs = (question: Look | null, stopToo: boolean) =>
  !question ||
  Boolean(question.unknown) ||
  !question.servers.every((server) => stopToo && canStopHere(server))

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
 * What happens to a chat's servers when it leaves the list. Archived, they run
 * on, and the person is told, with a way to stop them. Deleted, they stop if the
 * person was asked and left the tick.
 */
export function useLeftServers(conversations: readonly Conversation[]): {
  /** After it was archived, or taken out again: then the notice goes. */
  afterArchive: (chatId: string, archived: boolean) => void
  /** Read them for the question before a delete; undefined: no question. */
  lookBeforeDelete: (chatId: string | undefined) => void
  /**
   * At the click on Delete: whether the deletion leaves the chat's background
   * jobs running, and what to do once the chat is gone. Only what the question
   * had by then, with its tick, is stopped, and the jobs end only with a yes to
   * all it named. The question stays as it is meanwhile, and gets what was found
   * since when the chat isn't deleted.
   */
  atDelete: (chat: Pick<Conversation, 'id' | 'title'>) => {
    keepJobs: boolean
    after: (how: 'deleted' | 'failed' | 'unknown') => void
  }
  /** Which commands a deletion confirmed now ends, as the question says it. */
  endingCommands: string | null
  /** The part of that question about them. */
  ofDeleted: ReactNode
  notice: ReactNode
} {
  const [left, setLeft] = useState<readonly Left[]>([])
  /** The chat the question is about. */
  const [chatId, setChatId] = useState<string>()
  /** What the question says; nothing until it was looked. */
  const [asked, setAsked] = useState<Look | null>(null)
  const [stopToo, setStopToo] = useState(true)
  const [deleting, setDeleting] = useState(false)
  /** Chats whose jobs a failed deletion may have ended: no other choice left. */
  const [settled, setSettled] = useState<ReadonlySet<string>>(new Set())
  /**
   * `keepJobs` of deletions nobody heard the end of. A new try only joins such
   * a deletion, so the harness goes on with the first choice.
   */
  const [underWay, setUnderWay] = useState<ReadonlyMap<string, boolean>>(
    new Map(),
  )
  const latest = useRef({ conversations, asked, stopToo, underWay })
  latest.current = { conversations, asked, stopToo, underWay }
  const catalog = useHarnessCatalog(useKnownChatCapabilities().harnesses)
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

  /** The last step of each chat: a look that comes later says nothing. */
  const archiving = useRef(new Map<string, symbol>())
  const afterArchive = useCallback(
    (chatId: string, archived: boolean) => {
      const step = Symbol(chatId)
      archiving.current.set(chatId, step)
      if (!archived) {
        setLeft((current) =>
          current.filter((it) => it.chatId !== chatId || it.gone === 'deleted'),
        )
        return
      }
      const { conversations: chats } = latest.current
      const chat = chats.find(({ id }) => id === chatId)?.title ?? ''
      void serversOf(chatId, chats).then((found) => {
        if (archiving.current.get(chatId) === step)
          say({ chatId, chat, gone: 'archived', ...found })
      })
    },
    [say],
  )

  const lookBeforeDelete = useCallback((chatId: string | undefined) => {
    setChatId(chatId)
    if (chatId === undefined) {
      looking.current.chat = undefined
      return
    }
    setAsked(null)
    setStopToo(true)
    setDeleting(false)
    const found = serversOf(chatId, latest.current.conversations)
    const mine: typeof looking.current = { chat: chatId, found }
    looking.current = mine
    void found.then((look) => {
      // Not of an earlier opening of the same question.
      if (looking.current === mine && mine.chat && !mine.deleting)
        setAsked(look)
    })
  }, [])

  const atDelete = useCallback(
    ({ id: chatId, title: chat }: Pick<Conversation, 'id' | 'title'>) => {
      const { asked: question, stopToo: stop, underWay } = latest.current
      const look = looking.current
      look.deleting = true
      setDeleting(true)
      const stops = (server: RunningServer) => stop && canStopHere(server)
      const keepJobs = underWay.get(chatId) ?? keepsJobs(question, stop)
      const tell = (rest: Rest) =>
        say({ chatId, chat, gone: 'deleted', ...rest })
      const after = (how: 'deleted' | 'failed' | 'unknown') => {
        setUnderWay((chats) => {
          const next = new Map(chats)
          next.delete(chatId)
          return how === 'unknown' ? next.set(chatId, keepJobs) : next
        })
        if (how !== 'deleted') {
          look.deleting = false
          setDeleting(false)
          if (!keepJobs && question && question.servers.length > 0)
            setSettled((chats) => new Set(chats).add(chatId))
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
        const stoppable = question.servers.filter(stops)
        if (stoppable.length > 0) void stopAll(stoppable).then(tell)
      }
      return { keepJobs, after }
    },
    [say],
  )

  const endingCommands = (): string | null => {
    if (chatId === undefined) return null
    if (!(underWay.get(chatId) ?? keepsJobs(asked, stopToo)))
      return 'Any commands still running in the background will end too.'
    // These end with the harness's own session, whatever is chosen here.
    const own = ownHarnessOf(chatId, conversations, catalog)
    return own ? `What ${own.name} itself still runs will end too.` : null
  }

  return {
    afterArchive,
    lookBeforeDelete,
    atDelete,
    endingCommands: endingCommands(),
    ofDeleted: asked ? (
      <OfDeleted
        look={asked}
        stopToo={stopToo}
        onStopToo={setStopToo}
        fixed={deleting || settled.has(chatId ?? '')}
      />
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
  fixed,
}: {
  look: Look
  stopToo: boolean
  onStopToo: (stop: boolean) => void
  /** The choice went with a deletion. */
  fixed: boolean
}) {
  // It is no reason against deleting the chat: any that run go on.
  if (unknown)
    return (
      <p className="text-sm">
        {NOT_CHECKED}: {unknown}. Some may go on.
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
          disabled={fixed}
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
          ? `Some that “${chat}” started may go on after it was ${gone}: ${unknown}.`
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
