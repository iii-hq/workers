import { Pencil } from '@iii-workers/icons'
import {
  createContext,
  type ReactNode,
  useContext,
  useMemo,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { IconButton } from '@/components/ui/IconButton'
import { hydrateDraftAttachments } from '@/lib/attachments/draft-hydrate'
import { base64ToBlob } from '@/lib/attachments/store'
import type { ChatBackend, GoBackPlace } from '@/lib/backend'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import { cn } from '@/lib/utils'
import type { Attachment, Message, UserMessage } from '@/types/chat'

// "Edit from here" (`harness::go-back`): the chat goes on from before one of the
// person's messages, whose words and files return to the composer. What came
// after stays, and a line in the chat brings it back.

/** What a chat lets its messages do; `null` where it can't go back. */
interface GoBack {
  /** Why not now, on the button. */
  blocked: string | null
  /** The person's last message: the only one with the button on a touch screen. */
  lastId?: string
  edit: (message: UserMessage) => void
  bringBack: (markerId: string) => void
}

export const GoBackContext = createContext<GoBack | null>(null)

export const EDIT_FROM_HERE = 'Edit from here'
const STOP_FIRST = 'Stop the turn first'
const GOING = 'The chat is going back'

/** Typed by the person and stored: something the chat can go back to. */
function isTheirs(message: UserMessage): boolean {
  return (
    message.id.startsWith('e_') &&
    !message.notification &&
    !message.reaction &&
    !message.spawn &&
    !message.validation &&
    !message.command
  )
}

/** The button on a message, beside "Copy message". */
export function EditFromHere({ message }: { message: UserMessage }) {
  const goBack = useContext(GoBackContext)
  if (!goBack || !isTheirs(message)) return null
  const label = goBack.blocked
    ? `${EDIT_FROM_HERE}. ${goBack.blocked}.`
    : EDIT_FROM_HERE
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <IconButton
            label={label}
            size="sm"
            data-message-action="edit"
            data-edit-from-here=""
            data-last={goBack.lastId === message.id || undefined}
            // Still reached by keyboard and pointer, so that it can say why.
            aria-disabled={goBack.blocked !== null || undefined}
            className={cn(
              'chat-message-action',
              goBack.blocked && 'cursor-default',
            )}
            onClick={() => {
              if (!goBack.blocked) goBack.edit(message)
            }}
          >
            <Pencil aria-hidden className="size-4" />
          </IconButton>
        }
      />
      <TooltipContent side="bottom">{label}</TooltipContent>
    </Tooltip>
  )
}

/** Where the chat went back, and the way to what it left. */
export function WentBackLine({
  id,
  messages,
  broughtBack,
  leadsBack,
}: {
  id: string
  messages: number
  broughtBack: boolean
  leadsBack: boolean
}) {
  const goBack = useContext(GoBackContext)
  // Nothing was written on the way that was left: there is nothing to show.
  const shows = goBack && leadsBack && messages > 0
  if (!shows && broughtBack) return null
  return (
    <div
      data-went-back=""
      className="my-2 flex flex-wrap items-center justify-center gap-x-2 text-xs text-ink-faint"
    >
      <span>
        {broughtBack ? 'You brought this part back here' : 'You went back here'}
      </span>
      {shows ? (
        <Button
          variant="link"
          size="xs"
          disabled={goBack.blocked !== null}
          title={goBack.blocked ?? undefined}
          onClick={() => goBack.bringBack(id)}
        >
          {broughtBack ? 'Show the other part' : 'Show what came after'} (
          {messages} {messages === 1 ? 'message' : 'messages'})
        </Button>
      ) : null}
    </div>
  )
}

interface Options {
  backend: ChatBackend
  sessionId: string
  /** The engine and the chat's agent can go back, and it is the person's own chat. */
  able: boolean
  working: boolean
  /** Messages of the person wait in the chat's queue. */
  waiting: boolean
  messages: readonly Message[]
  /** The message's words and files, back in the composer. */
  onEdit: (payload: { text: string; attachments: Attachment[] }) => void
  onNotice: (text: string) => void
}

/** Chips that stand for something in the words, which still carry it. */
const IN_THE_WORDS = ['text/x-skill', 'text/x-file-mention']

/** The largest file the store gives out in one answer (`session::get-attachment`). */
const MAX_WHOLE_BYTES = 47 * 1024 * 1024

/** The files of a stored message, as fresh ones: the message that is left keeps its
 * own. Throws the name of one that can't be loaded. */
async function freshFiles(
  sessionId: string,
  message: UserMessage,
): Promise<Attachment[]> {
  const files = (message.attachments ?? []).filter(
    (file) => !IN_THE_WORDS.includes(file.type),
  )
  const loaded = await hydrateDraftAttachments(sessionId, files)
  return files.map((file) => {
    const bytes = loaded.get(file.id) ?? ownBytes(file)
    if (!bytes) {
      throw new Error(
        file.size > MAX_WHOLE_BYTES
          ? `“${file.name}” is too large to put back into the box, so nothing was changed.`
          : `“${file.name}” can't be loaded any more, so nothing was changed.`,
      )
    }
    return {
      ...file,
      ...bytes,
      id: crypto.randomUUID(),
      attachmentId: undefined,
    }
  })
}

/** What the chat holds of `file` itself: one just sent, or a picture that was stored
 * inside its message. */
function ownBytes(file: Attachment): Pick<Attachment, 'file'> | null {
  if (file.file) return { file: file.file }
  const data = file.dataUrl?.match(/^data:[^,]*;base64,(.*)$/s)?.[1]
  if (!data) return null
  const blob = base64ToBlob(data, file.type)
  return { file: new File([blob], file.name, { type: file.type }) }
}

export function useGoBack(options: Options): {
  value: GoBack | null
  dialog: ReactNode
} {
  const { backend, sessionId, able, working, messages, onEdit, onNotice } =
    options
  // The key makes a call repeated after a lost answer go back once.
  // Letting go can take the agent a few seconds.
  const [going, setGoing] = useState(false)
  const [editing, setEditing] = useState<{
    message: UserMessage
    key: string
  } | null>(null)
  const go = backend.goBack
  const lastId = useMemo(() => {
    const theirs = (message: Message): message is UserMessage =>
      message.role === 'user' && isTheirs(message)
    return messages.filter(theirs).at(-1)?.id
  }, [messages])

  const value = useMemo<GoBack | null>(() => {
    if (!able || !go) return null
    const bringBack = async (marker: string) => {
      const place: GoBackPlace = { markerId: entryIdOfMessage(marker) }
      setGoing(true)
      const result = await go(sessionId, place, crypto.randomUUID())
      setGoing(false)
      if (result.status === 'refused') onNotice(result.message)
    }
    return {
      blocked: working ? STOP_FIRST : going ? GOING : null,
      lastId,
      edit: (message) => setEditing({ message, key: crypto.randomUUID() }),
      bringBack: (marker) => void bringBack(marker),
    }
  }, [able, go, sessionId, working, going, lastId, onNotice])

  const confirm = async () => {
    if (!editing || !go) return
    // Before anything changes: one that is gone stops it all.
    const { message, key } = editing
    const attachments = await freshFiles(sessionId, message)
    const place: GoBackPlace = { beforeEntryId: entryIdOfMessage(message.id) }
    const result = await go(sessionId, place, key)
    if (result.status === 'refused') throw new Error(result.message)
    onEdit({ text: message.content, attachments })
  }
  const dialog = (
    <ConfirmDialog
      open={editing !== null}
      onOpenChange={(open) => {
        if (!open) setEditing(null)
      }}
      title="Edit from here?"
      description={`The chat goes back to before this message, and the message returns to the box. You can bring back what came after. ${options.waiting ? 'The messages that wait stay paused. ' : ''}Your files stay as they are.`}
      confirmLabel="Go back"
      busyLabel="Going back…"
      returnFocus="cancel"
      onConfirm={confirm}
    />
  )
  return { value, dialog }
}
