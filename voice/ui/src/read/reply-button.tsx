/**
 * "Read aloud" under each finished reply. The reply leaves the page when it is
 * scrolled away and its button with it, so what is read is the page's
 * (`./reading`), and the button only shows it. Where text of the reply is
 * marked, it reads from there.
 */

import { IconButton } from '@iii-dev/console-ui'
import { Square, Volume2 } from '@iii-workers/icons'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { readingSettings } from '../lib/reading-settings'
import type { ReplyActionProps } from '../lib/types'
import { markedIn, startOf } from './marked'
import { replyId } from './reader'
import type { Reading } from './reading'

export function readReply(reading: Reading) {
  const { playback, reader } = reading
  function ReadReply({ sessionId, messageId, text, element, reveal }: ReplyActionProps) {
    const { phase } = useSyncExternalStore(playback.subscribe, playback.getState, playback.getState)
    const id = replyId(messageId, text)
    const elements = () => { const now = element(); return now ? [now] : [] }
    const now = reader.getHeard()?.passage ?? reader.now()
    // A voice chat reads it under the entry's own name: its text was not whole yet.
    const read = now?.session === sessionId && (now.id === id || now.id === messageId) && phase !== 'idle' && phase !== 'error'
    // Taken as the press begins: a finger lets go of the mark before the click comes.
    const mark = useRef<Range | null>(null)
    const [isMarked, setMarked] = useState(false)
    const look = () => {
      mark.current = markedIn(element())
      setMarked(mark.current !== null)
    }
    // A chat that was read again draws the reply elsewhere: the light goes there. In a voice chat an entry is read
    // whole, and this button may be under one of several texts of it.
    useEffect(() => { if (read && now) reader.drawnBy(now.id, now.id === id ? elements : now.elements, reveal) })
    return (
      <IconButton
        label={read ? 'Stop reading aloud' : 'Read aloud'}
        className="voice-reply-action"
        tooltip={!read && isMarked ? 'Read aloud from the marked text' : undefined}
        onPointerEnter={look}
        onFocus={look}
        onPointerDown={look}
        // The mark stays to be seen. Not on pointerdown: WebKit then sends no click after a tap.
        onMouseDown={(event: React.MouseEvent) => event.preventDefault()}
        aria-busy={(read && phase === 'loading') || undefined}
        onClick={(event: React.MouseEvent) => {
          // The keyboard and a screen reader press without a pointer.
          if (event.detail === 0) look()
          if (read) reading.stop()
          else {
            const drawn = element()
            const { code } = readingSettings()
            const start = mark.current && drawn ? startOf(mark.current, drawn, code) : undefined
            void reader.readMessage({ id, session: sessionId, elements, reveal, code, asked: true }, text, start)
          }
        }}
      >
        {read ? <Square size={16} /> : <Volume2 size={16} />}
      </IconButton>
    )
  }
  return { id: 'voice-read-reply', render: ReadReply }
}
