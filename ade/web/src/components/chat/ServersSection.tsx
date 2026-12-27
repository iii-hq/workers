// Adapted from T3 Code (apps/web/src/components/chat/ThreadServersPanel.tsx).
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
import { formatDateTime } from '@iii-dev/console-ui/format'
import {
  ChevronDown,
  Globe,
  LoaderCircle,
  Square,
  TriangleAlert,
  X,
} from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { AnsiText } from '@/components/ui/AnsiText'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { StatusDot } from '@/components/ui/StatusDot'
import { type RunningServer, stopServer } from '@/lib/backend/servers'
import { capRows } from '@/lib/chat-aside'
import { errorCode, errText } from '@/lib/errors'
import { useOpenServer } from '@/lib/open-server'
import {
  dismissEndedServer,
  type EndedServer,
  readServers,
  type ServersState,
} from '@/lib/running-servers'
import {
  isOpenToNetwork,
  portsText,
  programName,
  programsOf,
  type ServerProgram,
  serverName,
  stopLabel,
} from '@/lib/server-rows'
import { getSession } from '@/lib/sessions/api'
import { cn } from '@/lib/utils'
import { Row, Section, ShowMore } from './context-panel-parts'
import { RowAction } from './RowAction'

const CAP = 4

const STARTED_FROM: Record<NonNullable<RunningServer['from']>, string> = {
  agent: 'Agent',
  terminal: 'Terminal',
  script: 'Script',
}

/** The servers as the side panel of one chat shows them. */
export interface ChatServers {
  /** Started from this chat or one of its sub-agents. */
  own: ServerProgram[]
  others: ServerProgram[]
  ended: EndedServer[]
}

export function serversOfChat(
  { servers, ended }: ServersState,
  /** The chat and its sub-agents. */
  family: ReadonlySet<string>,
): ChatServers {
  const isOwn = (id: string | undefined) => id !== undefined && family.has(id)
  return {
    own: programsOf(servers.filter((server) => isOwn(server.session_id))),
    others: programsOf(servers.filter((server) => !isOwn(server.session_id))),
    ended: ended.filter(({ sessionId }) => isOwn(sessionId)),
  }
}

/**
 * The running servers: this chat's, with those that stopped by themselves,
 * and the machine's others under a fold.
 */
export function ServersSection({
  servers: { own, others, ended },
  agentNames,
  chatTitles,
}: {
  servers: ChatServers
  /** This chat's sub-agents, by their chat. */
  agentNames: ReadonlyMap<string, string>
  /** The chats this page knows. */
  chatTitles: ReadonlyMap<string, string>
}) {
  const [expanded, setExpanded] = useState(false)
  const [othersOpen, setOthersOpen] = useState(false)
  const rows = capRows(own, CAP, expanded)
  const [first] = own
  return (
    <Section
      id="servers"
      label="Servers"
      count={own.length || undefined}
      brief={
        <span className="truncate text-ink-faint">
          {first
            ? own.map(programName).join(', ')
            : `${others.length} on this machine`}
        </span>
      }
    >
      {rows.shown.map((program) => {
        const { session_id = '', from } = program.servers[0]
        return (
          <ProgramRow
            key={program.key}
            program={program}
            origin={agentNames.get(session_id) ?? (from && STARTED_FROM[from])}
          />
        )
      })}
      <ShowMore
        hidden={rows.hidden}
        expanded={expanded}
        total={own.length}
        cap={CAP}
        onToggle={() => setExpanded((open) => !open)}
      />
      {ended.map((server) => (
        <EndedRow key={server.jobId} server={server} />
      ))}
      {others.length > 0 ? (
        <Row
          icon={
            <ChevronDown
              aria-hidden
              className={othersOpen ? undefined : '-rotate-90'}
            />
          }
          label={`More on this machine · ${others.length}`}
          aria-expanded={othersOpen}
          onActivate={() => setOthersOpen((open) => !open)}
        />
      ) : null}
      {othersOpen ? (
        <OtherPrograms programs={others} chatTitles={chatTitles} />
      ) : null}
    </Section>
  )
}

function OtherPrograms({
  programs,
  chatTitles,
}: {
  programs: readonly ServerProgram[]
  chatTitles: ReadonlyMap<string, string>
}) {
  const unknown = programs
    .map(({ servers }) => servers[0].session_id)
    .filter((id) => id !== undefined && !chatTitles.has(id))
  const looked = useChatLookup([...new Set(unknown)] as string[])
  return programs.map((program) => {
    const { session_id: id } = program.servers[0]
    const chat = id && (chatTitles.get(id) ?? looked.get(id) ?? ANOTHER_CHAT)
    return (
      <ProgramRow
        key={program.key}
        program={program}
        origin={chat && `from ${chat}`}
        notOurs={{ chat }}
      />
    )
  })
}

const ANOTHER_CHAT = 'another chat'
const DELETED_CHAT = 'a deleted chat'

/** What to say of chats this page hasn't listed: archived, old or deleted. */
function useChatLookup(ids: readonly string[]): ReadonlyMap<string, string> {
  const [names, setNames] = useState<ReadonlyMap<string, string>>(new Map())
  const key = ids.join('\0')
  useEffect(() => {
    let over = false
    for (const id of key ? key.split('\0') : [])
      getSession(id)
        .then((meta) => {
          if (over) return
          const name = meta ? meta.title || ANOTHER_CHAT : DELETED_CHAT
          setNames((current) => new Map(current).set(id, name))
        })
        // Not known is not deleted.
        .catch(() => {})
    return () => {
      over = true
    }
  }, [key])
  return names
}

function ProgramRow({
  program,
  origin,
  notOurs,
}: {
  program: ServerProgram
  /** Who or where started it. */
  origin?: string
  /** Not this chat's: its stop asks first, and names the chat it is from. */
  notOurs?: { chat?: string }
}) {
  const [server, ...more] = program.servers
  const { open, hint, error: openError } = useOpenServer()
  const [stopping, setStopping] = useState(false)
  const [asking, setAsking] = useState(false)
  const [stopError, setStopError] = useState<string | null>(null)
  const error = stopError ?? openError
  const name = programName(program)

  const stop = async (asked = false) => {
    if (asked) {
      // What goes wrong is said in the dialog.
      await stopServer(server.id, true)
      void readServers()
      return
    }
    if (stopping) return
    setStopping(true)
    setStopError(null)
    try {
      await stopServer(server.id)
      void readServers()
    } catch (err) {
      if (errorCode(err) === 'ask_first') setAsking(true)
      else setStopError(`Couldn't stop it: ${errText(err)}`)
    } finally {
      setStopping(false)
    }
  }

  const label = stopLabel(program)
  return (
    <div className="flex flex-col">
      <Row
        icon={<Globe aria-hidden />}
        label={server.name}
        suffix={portsText(program.servers.map(({ port }) => port))}
        ariaLabel={`Open ${server.name} on ${server.port}`}
        title={[hint, server.folder].filter(Boolean).join('\n')}
        // The network first: a narrow panel cuts the end.
        description={
          <span className="truncate">
            {[
              isOpenToNetwork(program) ? 'reachable from the network' : null,
              origin,
              server.folder && basename(server.folder),
            ]
              .filter(Boolean)
              .join(' · ')}
          </span>
        }
        onClick={(event) => open(server.url, event)}
        onAuxClick={(event) => open(server.url, event)}
        actions={
          <RowAction
            label={label}
            tooltip={server.can_stop ? label : server.why_not}
            disabled={!server.can_stop || stopping}
            busy={stopping}
            onClick={() =>
              server.ask_first || notOurs ? setAsking(true) : void stop()
            }
          >
            {stopping ? (
              <LoaderCircle
                aria-hidden
                className="animate-spin motion-reduce:animate-none"
              />
            ) : (
              <Square
                aria-hidden
                className={cn('fill-current', !server.can_stop && 'opacity-50')}
              />
            )}
          </RowAction>
        }
      />
      {more.length > 0 ? (
        <div className="flex flex-wrap gap-1 pb-1 pl-7">
          {more.map(({ id, port, url }) => (
            <Button
              key={id}
              variant="secondary"
              size="xs"
              className="pointer-coarse:h-control-touch"
              aria-label={`Open ${server.name} on ${port}`}
              onClick={(event) => open(url, event)}
              onAuxClick={(event) => open(url, event)}
            >
              {port}
            </Button>
          ))}
        </div>
      ) : null}
      {error ? (
        <p
          role="alert"
          className="pr-2 pb-1 pl-7 text-xs break-words text-alert"
        >
          {error}
        </p>
      ) : null}
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title={`Stop ${name}?`}
        description={askText(program, notOurs?.chat)}
        confirmLabel="Stop"
        busyLabel="Stopping…"
        tone="danger"
        onConfirm={() => stop(true)}
      />
    </div>
  )
}

/** What a stop of something this chat didn't start has to say first. */
function askText({ servers }: ServerProgram, chat?: string) {
  const [{ folder, session_id, ask_first }] = servers
  const own = new Set(servers.map(({ port }) => port))
  const more = servers
    .flatMap(({ also_ends = [] }) => also_ends)
    .filter((port) => !own.has(port))
  const title =
    chat === ANOTHER_CHAT || chat === DELETED_CHAT ? chat : `“${chat}”`
  return [
    folder ? `It runs in ${folder}.` : null,
    chat ? `It was started from ${title}.` : null,
    session_id ? null : "It wasn't started from a chat.",
    more.length > 0
      ? `What runs on ${portsText(more)} ends with it${session_id && ask_first ? ", and wasn't all started from a chat" : ''}.`
      : null,
  ]
    .filter(Boolean)
    .join(' ')
}

/** Its job ended and nobody stopped it: said until it is closed. */
function EndedRow({ server }: { server: EndedServer }) {
  const [open, setOpen] = useState(false)
  const name = serverName(server)
  const at = formatDateTime(server.endedAtMs, {
    date: false,
    time: { hour: '2-digit', minute: '2-digit' },
  })
  return (
    <div className="flex flex-col">
      <Row
        icon={<TriangleAlert aria-hidden className="text-warn" />}
        label={server.name}
        suffix={portsText(server.ports)}
        description={
          <>
            <StatusDot tone="ghost" />
            stopped by itself, {at}
          </>
        }
        title={server.folder}
        aria-expanded={open}
        onActivate={() => setOpen((current) => !current)}
        actions={
          <RowAction
            label={`Dismiss ${name}`}
            tooltip="Dismiss"
            onClick={() => dismissEndedServer(server.jobId)}
          >
            <X aria-hidden />
          </RowAction>
        }
      />
      {open ? (
        <pre className="m-0 mb-1 ml-7 max-h-48 overflow-auto font-mono text-xs break-words whitespace-pre-wrap text-ink-faint">
          {server.output ? (
            <AnsiText text={server.output} />
          ) : (
            'It printed nothing.'
          )}
        </pre>
      ) : null}
    </div>
  )
}

function basename(path: string): string {
  return path.replace(/\/+$/, '').split('/').pop() || path
}
