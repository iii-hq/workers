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
import type { Moment } from './api'
import { goesOut, NEEDS_A_MACHINE, waitsIn } from './later'
import { useChat } from './model'
import { useScreen } from './screen'
import { PickTime, WhenItems } from './when'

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

/** What goes out later in a conversation, or in a thread of it. */
export function GoesOut({ conversation, thread }: { conversation: string; thread?: string }) {
  const { model, show } = useScreen()
  const here = waitsIn(
    useChat(model, (s) => s.scheduled),
    conversation,
    thread,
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
