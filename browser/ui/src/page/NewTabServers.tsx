/**
 * The servers that run, on an empty tab: this chat's first, then the rest of
 * the machine. One click opens one. Not there while there is nothing to list,
 * or nobody who can tell.
 */

import { type Host, List, ListGroup, ListGroupLabel, ListItem } from '@iii-dev/console-ui'
import { Globe } from '@iii-workers/icons'
import { useMemo } from 'react'
import { type RunningServer, useRunningServers } from '../lib/running-servers'
import { useVisibleChats } from '../lib/visible-chat'

export interface ServerGroups {
  chat: readonly RunningServer[]
  more: readonly RunningServer[]
}

/** `chatOf` says which chat a conversation is part of. */
export function serverGroups(
  servers: readonly RunningServer[],
  chat: string | null,
  chatOf: (conversation: string) => string,
): ServerGroups {
  const own = (server: RunningServer) =>
    chat !== null && !!server.session_id && chatOf(server.session_id) === chat
  return { chat: servers.filter(own), more: servers.filter((server) => !own(server)) }
}

/** `vite in shop`: which program, and which of several projects. */
function describe({ name, folder }: RunningServer): string {
  const project = folder?.split(/[\\/]/).filter(Boolean).pop()
  return [name || 'Listening', project].filter(Boolean).join(' in ')
}

export function NewTabServers({
  host,
  chat,
  on,
  otherLocalhost = false,
  onOpen,
}: {
  host: Host
  /** The chat whose servers come first. */
  chat: string | null
  /** The page is on screen. */
  on: boolean
  /** `localhost` in the tab it opens in is not this worker's. */
  otherLocalhost?: boolean
  onOpen: (url: string) => void
}) {
  const servers = useRunningServers(host.iii, on && !otherLocalhost)
  const conversations = useMemo(
    () => [...new Set((servers ?? []).flatMap((s) => s.session_id || []))],
    [servers],
  )
  const chatOf = useVisibleChats(host.iii, conversations)
  if (!servers || servers.length === 0) return null
  const groups = serverGroups(servers, chat, chatOf)
  const group = (label: string, rows: readonly RunningServer[]) =>
    rows.length > 0 ? (
      <ListGroup aria-label={label} role="group">
        <ListGroupLabel>{label}</ListGroupLabel>
        {rows.map((server) => (
          <ListItem
            key={server.id}
            leading={<Globe size={16} aria-hidden />}
            label={`localhost:${server.port}`}
            description={describe(server)}
            title={`Open ${server.url}`}
            onClick={() => onOpen(server.url)}
          />
        ))}
      </ListGroup>
    ) : null
  return (
    <List className="br-ui-servers">
      {group('Running in this chat', groups.chat)}
      {group(
        groups.chat.length > 0 ? 'More on this machine' : 'Running on this machine',
        groups.more,
      )}
    </List>
  )
}
