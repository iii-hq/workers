import { Bell, X } from '@iii-workers/icons'
import { useState } from 'react'
import {
  DropdownMenuRadioGroup,
  DropdownMenuSeparator,
  DropdownMenuSub,
} from '@/components/shadcn/dropdown-menu'
import {
  ChatMenuItem,
  ChatMenuRadioItem,
  ChatMenuSubContent,
  ChatMenuSubTrigger,
} from '@/components/ui/ChatMenu'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  coversQuestions,
  type Except,
  type KeptSwitch,
  type Switch,
  topicName,
  useChatSwitch,
} from '@/lib/notification-switch'

type Choice = 'on' | 'off' | 'only' | 'inherit'

const LABEL: Record<Choice, string> = {
  on: 'On',
  off: 'Off',
  only: 'Only for',
  inherit: 'As everywhere',
}

/** Whether the person is told of this chat: a menu inside a chat's menu. */
export function NotificationsMenu({ sessionId }: { sessionId: string }) {
  const { notifications } = useKnownChatCapabilities()
  const [open, setOpen] = useState(false)
  if (!notifications) return null
  return (
    <DropdownMenuSub open={open} onOpenChange={setOpen}>
      <ChatMenuSubTrigger>
        <Bell aria-hidden />
        Notifications
      </ChatMenuSubTrigger>
      <ChatMenuSubContent data-row-menu="" className="w-64">
        <NotificationsChoices sessionId={sessionId} open={open} />
      </ChatMenuSubContent>
    </DropdownMenuSub>
  )
}

export function NotificationsChoices({
  sessionId,
  open,
}: {
  sessionId: string
  open: boolean
}) {
  const { quietNotices } = useKnownChatCapabilities()
  const { value, error, set } = useChatSwitch(sessionId, open)
  const { mode, except }: Switch = value?.chat ?? {
    mode: 'inherit',
    except: [],
  }
  const choice: Choice = mode === 'off' && except.length ? 'only' : mode
  const chosen = value !== null
  // The person took back what an agent set: until they say otherwise it asks
  // them. With a choice of theirs there would be more to lose than that.
  const keepsAgentOut =
    value?.chat !== undefined &&
    !value.chat.byAgent &&
    mode === 'inherit' &&
    except.length === 0

  const choose = (next: string) => {
    if (next === choice || next === 'only') return
    // "Off" is all of it; the menu says so then.
    const questions = next === 'off' && quietNotices
    void set({ mode: next as Switch['mode'], except: [] }, { questions })
  }
  const without = (gone: Except) =>
    void set(
      { mode, except: except.filter(({ topic }) => topic !== gone.topic) },
      { questions: value?.chat?.questions },
    )

  return (
    <>
      <DropdownMenuRadioGroup
        value={chosen ? choice : ''}
        onValueChange={choose}
      >
        <ChatMenuRadioItem value="on" disabled={!chosen}>
          {LABEL.on}
        </ChatMenuRadioItem>
        <ChatMenuRadioItem value="off" disabled={!chosen}>
          {LABEL.off}
        </ChatMenuRadioItem>
        {choice === 'only' ? (
          <ChatMenuRadioItem value="only">{LABEL.only}</ChatMenuRadioItem>
        ) : null}
        {choice === 'only' ? (
          <Exceptions of={except} onRemove={without} />
        ) : null}
        <ChatMenuRadioItem value="inherit" disabled={!chosen}>
          <span className="flex-1">
            {value?.project ? 'As in the project' : LABEL.inherit}
          </span>
          {chosen && choice === 'inherit' ? (
            <span className="text-ink-faint">{value.on ? 'On' : 'Off'}</span>
          ) : null}
        </ChatMenuRadioItem>
      </DropdownMenuRadioGroup>
      {choice !== 'only' && except.length ? (
        <>
          <p className="px-2 pt-1.5 text-xs text-ink-faint">
            {mode === 'on' ? 'But not for' : 'And in any case for'}
          </p>
          <Exceptions of={except} onRemove={without} />
        </>
      ) : null}
      {keepsAgentOut ? (
        <>
          <DropdownMenuSeparator />
          <ChatMenuItem
            closeOnClick={false}
            onClick={() =>
              void set({ mode: 'inherit', except: [] }, { agentMay: true })
            }
          >
            Let the agent decide again
          </ChatMenuItem>
        </>
      ) : null}
      {error ? (
        <p role="alert" className="px-2 py-1.5 text-xs text-alert">
          {error}
        </p>
      ) : value?.chat ? (
        <Questions
          of={value.chat}
          ring={value.questionsRing}
          quietNotices={quietNotices}
        />
      ) : null}
    </>
  )
}

/** What a chat that is off does with its questions and approvals. */
function Questions({
  of,
  ring,
  quietNotices,
}: {
  of: KeptSwitch
  ring: boolean
  quietNotices: boolean
}) {
  const known = quietNotices && of.questions !== undefined
  if (known ? !coversQuestions(of) : of.mode !== 'off') return null
  const says = !known
    ? 'What agents and programs send you about this chat. iii’s own notices are in Settings.'
    : of.questions
      ? 'Questions are silent too. The chat still shows that it needs you.'
      : ring
        ? 'Questions and approvals still ring.'
        : 'Questions and approvals still show here, without a sound.'
  return <p className="px-2 py-1.5 text-xs text-ink-faint">{says}</p>
}

function Exceptions({
  of,
  onRemove,
}: {
  of: readonly Except[]
  onRemove: (except: Except) => void
}) {
  return of.map((except) => (
    <ChatMenuItem
      key={except.topic}
      closeOnClick={false}
      onClick={() => onRemove(except)}
    >
      <span className="ml-6 min-w-0 flex-1">
        <span className="sr-only">Remove </span>
        <span className="block truncate">{topicName(except.topic)}</span>
        {except.says ? (
          <span className="block text-xs whitespace-normal text-ink-faint">
            {except.by_agent ? 'Noted by the agent: ' : ''}
            {except.says}
          </span>
        ) : null}
      </span>
      <X aria-hidden />
    </ChatMenuItem>
  ))
}
