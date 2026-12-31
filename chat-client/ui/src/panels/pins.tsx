/** What is pinned in a conversation: a tab of its details. The pin that was made last stands first. */

import { EmptyState, IconButton, Skeleton } from '@iii-dev/console-ui'
import { PinOff } from '@iii-workers/icons'
import { useEffect, useMemo, useState } from 'react'
import type { Conversation, Message } from '../api'
import { Avatar, firstName, Tile, useWhen } from '../bits'
import { Hit, Hits } from '../hit'
import { wordsOf } from '../message-actions'
import { plain } from '../plain'
import { lastWins } from '../reads'
import { say } from '../say'
import { useScreen } from '../screen'

/** Undefined while they are read. */
function usePins(conversation: string) {
  const { model } = useScreen()
  const [pins, setPins] = useState<Message[]>()
  const [error, setError] = useState<string | null>(null)
  const read = useMemo(() => {
    const ask = lastWins(() => model.call<{ messages: Message[] }>('conversation::pins', { conversation }))
    return async () => {
      try {
        const found = await ask()
        if (!found) return
        setPins(found.messages)
        setError(null)
      } catch (e) {
        setError(say(e))
      }
    }
  }, [model, conversation])
  useEffect(() => {
    void read()
    return model.onMessages((id) => id === conversation && void read())
  }, [model, conversation, read])
  return { pins, error, read }
}

export function Pins({ conversation }: { conversation: Conversation }) {
  return <List conversation={conversation} key={conversation.id} />
}

function List({ conversation: c }: { conversation: Conversation }) {
  const { model, me, status, act, openLink } = useScreen()
  const when = useWhen()
  const { pins, error, read } = usePins(c.id)
  const canUnpin = c.member && !c.archived && !c.blocked && status.can.pins
  if (error && !pins) {
    return (
      <EmptyState
        action={{ label: 'Try again', onClick: () => void read() }}
        compact
        description={error}
        title="The pins could not be read"
      />
    )
  }
  if (!pins) {
    return (
      <div aria-hidden className="tc-loading">
        {[70, 45, 60].map((width) => (
          <div className="tc-loading__row" key={width}>
            <Skeleton className="tc-loading__avatar" />
            <div>
              <Skeleton className="tc-loading__name" />
              <Skeleton className="tc-loading__text" style={{ width: `${width}%` }} />
            </div>
          </div>
        ))}
      </div>
    )
  }
  if (pins.length === 0) {
    return (
      <EmptyState compact description="Pin a message from its menu, and everyone here finds it." title="No pins yet" />
    )
  }
  return (
    <Hits label="Pinned messages">
      {pins.map((m) => (
        <Hit
          actions={
            canUnpin ? (
              <IconButton
                label="Unpin"
                onClick={() => act(() => model.call('message::pin', { message: m.id, on: false }))}
                size="sm"
              >
                <PinOff size={16} />
              </IconButton>
            ) : undefined
          }
          at={when.short(m.at)}
          foot={m.pinned ? `Pinned by ${firstName(m.pinned, me?.name)}` : undefined}
          glyph={
            m.app ? (
              <Tile>
                <span className="tc-tile__emoji">{m.app.icon}</span>
              </Tile>
            ) : (
              <Avatar person={m.person} />
            )
          }
          key={m.id}
          onOpen={() => openLink({ message: m.id })}
          text={plain(wordsOf(m)) || m.files.map((f) => f.name).join(', ')}
          who={m.app?.name ?? m.person.display_name}
        />
      ))}
    </Hits>
  )
}
