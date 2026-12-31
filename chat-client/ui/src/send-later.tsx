/** Letting a message go out at a time: the button beside Send, its dialog, and the line that says what waits. */

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@iii-dev/console-ui'
import { CalendarClock, ChevronDown, ChevronRight } from '@iii-workers/icons'
import { useState } from 'react'
import type { Moment, Scheduled } from './api'
import { useChat } from './model'
import { useScreen } from './screen'
import { PickTime, WhenItems } from './when'

export const NEEDS_A_MACHINE = 'One of your machines has to be on at that time.'

/** `onChoose` lets the message go out then; what goes wrong is thrown, and said where the time was chosen. */
export function SendLater({ onChoose }: { onChoose: (at: number) => Promise<unknown> }) {
  const { act } = useScreen()
  const [picking, setPicking] = useState(false)
  const choose = (moment: Moment | null) => void (moment && act(() => onChoose(moment.at)))
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger aria-label="Send later" className="tc-tool" title="Send later" type="button">
          <ChevronDown size={16} />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="tc-menu" side="top">
          <DropdownMenuGroup>
            <DropdownMenuLabel>Send later</DropdownMenuLabel>
            <WhenItems onChoose={choose} onPick={() => setPicking(true)} purpose="send" />
          </DropdownMenuGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      {picking ? (
        <PickTime
          busyButton="Scheduling…"
          button="Send later"
          note={NEEDS_A_MACHINE}
          onChoose={(moment) => onChoose(moment.at)}
          onClose={() => setPicking(false)}
          purpose="send"
          says={(words) => `Goes out ${words}.`}
          title="Send later"
        />
      ) : null}
    </>
  )
}

/** "3 messages go out, the first tomorrow at 9:00". */
export function goesOut(waits: readonly Scheduled[]): string {
  const [first] = [...waits].sort((a, b) => a.at - b.at)
  return waits.length === 1
    ? `1 message goes out ${first.words}`
    : `${waits.length} messages go out, the first ${first.words}`
}

/** What goes out later in a conversation, or in a thread of it. */
export function GoesOut({ conversation, thread }: { conversation: string; thread?: string }) {
  const { model, show } = useScreen()
  const scheduled = useChat(model, (s) => s.scheduled)
  const here = scheduled.filter(
    (s) => !s.problem && s.place?.conversation === conversation && (s.place.thread ?? undefined) === thread,
  )
  if (here.length === 0) return null
  return (
    <button className="tc-line" onClick={() => show({ is: 'drafts', tab: 'scheduled' })} type="button">
      <CalendarClock size={16} />
      <span>{goesOut(here)}</span>
      <ChevronRight size={16} />
    </button>
  )
}
