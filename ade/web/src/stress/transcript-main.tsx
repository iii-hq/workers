/**
 * The transcript stress page (`/transcript-stress.html`, not in the console's
 * build): the real `MessageList` over a generated transcript, with no engine.
 * `pnpm test:lists` drives it to prove what jsdom cannot, since it has no
 * layout: the window stays bounded while a session grows, and scrolling keeps
 * the reader's place.
 *
 * URL params:
 *   ?turns=100  turns in the transcript (each adds a few rows)
 *   ?more=1  report older history to load, so prepends can land
 *   ?headbatch=1  start the transcript on a batch, so a page can merge into it
 *   ?uniform=46  one prose row per turn, this many repeats tall (46 is about
 *  800px, well over the estimate) and short every fifth turn
 *   ?words=170  one reply per turn: a single paragraph of this many long words
 *   ?mixed=1  replies with headings, lists and code, and thoughts between them
 *   ?asks=60  every tenth question has this many lines, so it folds; with
 *  `uniform` or `words` a turn has such a question too
 *   ?giant=200000  the reply in the middle has this many characters
 *   ?pictures=1  a picture in every third reply, under `/stress-picture/`:
 *  the test that drives the page answers for them, as late as it likes
 *   ?page=20  only the newest 20 turns are loaded, as a chat opens; the older
 *  ones come when they are asked for
 *   ?deaf=1  older turns never come
 *   ?sidebar=300  the real `ConversationSidebar` over this many chats instead
 */

import {
  type ComponentProps,
  type CSSProperties,
  type Ref,
  StrictMode,
  Suspense,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from 'react'
import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ConversationSidebar } from '@/components/sidebar/ConversationSidebar'
import type { Conversation, FunctionCallMessage, Message } from '@/types/chat'
import {
  ChatFind,
  useFindInChat,
} from '../components/chat/find/use-find-in-chat'
import type { ReturnFromFind } from '../components/chat/find/use-find-marks'
import { MessageList } from '../components/chat/MessageList'
import { useLoadReadingPlace } from '../components/chat/use-load-reading-place'
import type { StepToMessage } from '../components/chat/use-message-steps'
import '../index.css'

interface TranscriptDriver {
  /** Add turns at the tail, as a live session does. */
  append: (turns: number) => void
  /** Land older history above the current head. */
  prepend: (turns: number) => void
  /** Land calls directly above the head, merging into the batch there. */
  prependCalls: (id: string, calls: number) => void
  /** Start a batch at the tail with a call still running. */
  startBatch: (id: string, calls: number) => void
  settleBatch: (id: string) => void
  /** Grow the reply at the tail, as a streaming token does. */
  stream: (text: string) => void
  finishStream: () => void
  focus: (id: string | null) => void
  /** Hold a call for approval at the given turn. */
  holdForApproval: (turn: number) => void
  /** Whether a turn is running: what tells a batch between calls from an over one. */
  setWorking: (working: boolean) => void
  /** Park one call of a batch for approval. */
  holdCall: (id: string) => void
  /** Width of the pane in pixels; null gives it the whole page again. */
  resize: (width: number | null) => void
  /** Leave the chat (null) or open one: the transcript is mounted anew. */
  show: (chat: string | null) => void
  /** Take a message out, as a chat rewound elsewhere does. */
  remove: (id: string) => void
  /** The focus to the next (1) or previous (-1) message, as the keys do. */
  step: StepToMessage
  /** The answer being written came with a gap: all of its text anew. */
  rewrite: (text: string) => void
  /** Send a message, as the composer does. */
  send: (text: string) => void
  /** Open the search in the chat, as its key does. */
  find: () => void
  /** What the page shows now. */
  messages: () => readonly Message[]
}

interface SidebarDriver {
  /** Bring a chat to the top of the list, as new activity on it does. */
  touch: (id: string) => void
}

declare global {
  interface Window {
    __transcript?: TranscriptDriver
    __sidebar?: SidebarDriver
  }
}

const params = new URLSearchParams(window.location.search)
const initialTurns = Number(params.get('turns')) || 100
const hasMore = params.get('more') === '1'
const pageTurns = Number(params.get('page')) || 0
const deaf = params.get('deaf') === '1'
const headBatch = params.get('headbatch') === '1'
const uniform = Number(params.get('uniform')) || 0
const words = Number(params.get('words')) || 0
const mixed = params.get('mixed') === '1'
const giant = Number(params.get('giant')) || 0
const asks = Number(params.get('asks')) || 0
const pictures = params.get('pictures') === '1'

/** The last line of a long one is far below its fold. */
const question = (index: number) =>
  asks && index % 10 === 0
    ? [
        `Question ${index}`,
        ...Array.from(
          { length: asks },
          (_, line) => `Line ${line} of ${index}`,
        ),
        `Endline of ${index}.`,
      ].join('\n\n')
    : `Question ${index}`

const PROSE =
  'The transcript has to keep its reader in place while rows come and go. '

function call(
  id: string,
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage {
  return {
    id,
    role: 'function-call',
    functionId: 'shell::run',
    description: `call ${id}`,
    input: { command: id },
    output: { ok: true },
    functionCallId: `fc_${id}`,
    durationMs: 1_200,
    createdAt: 0,
    ...extra,
  }
}

/**
 * Real rows measure p50 431px, p90 1858px against a 320px estimate, so these
 * are wrong the way real ones are: mostly over it, some by thousands of pixels.
 */
function proseRepeats(shape: number): number {
  if (shape % 9 === 0) return 150
  if (shape % 4 === 0) return 40
  return 2 + ((shape * 5) % 20)
}

/** Replies as agents write them: not one long paragraph. */
function mixedReply(index: number, shape: number): string {
  const code = Array.from(
    { length: 3 + ((shape * 7) % 24) },
    (_, line) => `const value${line} = read(${index}, ${line})`,
  ).join('\n')
  const list = Array.from(
    { length: 2 + (shape % 6) },
    (_, item) => `- Point ${item}. ${PROSE.repeat(1 + ((shape + item) % 3))}`,
  ).join('\n')
  return [
    `Reply ${index}. ${PROSE.repeat(1 + (shape % 4))}`,
    shape % 3 === 0 ? `## What changed\n\n${list}` : '',
    shape % 4 === 1 ? `\`\`\`ts\n${code}\n\`\`\`` : '',
    shape % 5 === 0 ? PROSE.repeat(12) : '',
    shape % 2 === 0 ? `That is all for ${index}.` : '',
  ]
    .filter(Boolean)
    .join('\n\n')
}

function replyText(index: number, shape: number): string {
  if (giant && index === Math.floor(initialTurns / 2)) {
    const paragraph = `${PROSE.repeat(8)}\n\n`
    return paragraph.repeat(Math.ceil(giant / paragraph.length))
  }
  const text = mixed
    ? mixedReply(index, shape)
    : `Reply ${index}. ${PROSE.repeat(proseRepeats(shape))}`
  return pictures && shape % 3 === 1
    ? `Before picture ${index}.\n\n![picture ${index}](/stress-picture/${index}.svg)\n\nAfter picture ${index}. ${text}`
    : text
}

function turn(index: number): Message[] {
  const shape = Math.abs(index)
  if (uniform || words) {
    return [
      ...(asks
        ? [
            {
              id: `user-${index}`,
              role: 'user' as const,
              content: question(index),
              createdAt: 0,
            },
          ]
        : []),
      {
        id: `row-${index}`,
        role: 'assistant',
        content: words
          ? Array.from(
              { length: words },
              (_, word) => `extraordinarily${index}x${word}`,
            ).join(' ')
          : `Row ${index}. ${PROSE.repeat(shape % 5 === 0 ? 1 : uniform)}`,
        stopReason: 'end',
        createdAt: 0,
      },
    ]
  }
  const batch = (shape * 7) % 5
  return [
    {
      id: `user-${index}`,
      role: 'user',
      content: question(index),
      createdAt: 0,
    },
    {
      id: `intro-${index}`,
      role: 'assistant',
      content: `Intro ${index}. ${PROSE.repeat(1 + ((shape * 3) % 8))}`,
      stopReason: 'function_call',
      createdAt: 0,
    },
    ...Array.from({ length: batch + 1 }, (_, position) =>
      call(`call-${index}-${position}`),
    ),
    // Prose after a batch that more calls follow: a phase summary, the row a
    // working agent produces most, and the one whose neighbors are batches.
    {
      id: `progress-${index}`,
      role: 'assistant',
      content: `Progress ${index}. ${PROSE.repeat(1 + (shape % 3))}`,
      stopReason: 'function_call',
      createdAt: 0,
    },
    ...(mixed && shape % 2 === 0
      ? [
          {
            id: `thought-${index}`,
            role: 'thought' as const,
            content: `Thinking about ${index}. ${PROSE.repeat(6)}`,
            durationMs: 1200,
            createdAt: 0,
          },
        ]
      : []),
    call(`next-${index}`),
    {
      id: `reply-${index}`,
      role: 'assistant',
      content: replyText(index, shape),
      stopReason: 'end',
      createdAt: 0,
    },
  ]
}

/** Far from zero, so that older pages have times before it. */
const FIRST_TURN_AT = 1_700_000_000_000
const range = (from: number, count: number) =>
  Array.from({ length: count }, (_, offset) =>
    turn(from + offset).map((message, position) => ({
      ...message,
      createdAt: FIRST_TURN_AT + (from + offset) * 60_000 + position,
    })),
  ).flat()

const initialMessages = (): Message[] => [
  ...(headBatch ? [call('head-0'), call('head-1')] : []),
  ...(pageTurns
    ? range(initialTurns - pageTurns, pageTurns)
    : range(0, initialTurns)),
]

/** One for all draws, as the chat's own is: a new one would redraw every row. */
const resolveApproval = async () => undefined

const NO_HISTORY = { hasMore: false }
const wordsOf = (message: Message) =>
  message.role === 'user' || message.role === 'assistant'
    ? message.content
    : null

/** A chat as `ChatView` shows it: it loads the pages back to its place, and
 *  finds in itself. */
function Chat({
  loadOlder,
  findRef,
  ...props
}: ComponentProps<typeof MessageList> & {
  sessionId: string
  loadOlder: () => Promise<void>
  findRef: Ref<() => void>
}) {
  const loadingPlace = useLoadReadingPlace({
    chat: props.sessionId,
    messages: props.messages,
    hydrated: true,
    hasMore: props.history?.hasMore === true && pageTurns > 0,
    outranked: Boolean(props.focusMessageId),
    loadBackTo: loadOlder,
  })
  const viewRef = useRef<HTMLDivElement>(null)
  const returnRef = useRef<ReturnFromFind>(null)
  const find = useFindInChat(props.messages.length > 0)
  useImperativeHandle(findRef, () => find.show)
  return (
    <div ref={viewRef} className="relative flex min-h-0 flex-1 flex-col">
      {find.asked ? (
        <Suspense fallback={null}>
          <ChatFind
            asked={find.asked}
            onFound={find.onFound}
            viewRef={viewRef}
            onEscape={() => returnRef.current?.()}
            sessionId={props.sessionId}
            messages={props.messages}
            wordsOf={wordsOf}
            history={NO_HISTORY}
            loadBackTo={undefined}
          />
        </Suspense>
      ) : null}
      <MessageList
        {...props}
        finding={find.asked ? find.open : undefined}
        findMarks={find.marks}
        returnFromFindRef={returnRef}
        transcriptHydrated={!loadingPlace}
        onLoadOlder={() => void loadOlder().catch(() => {})}
      />
    </div>
  )
}

function App() {
  const [messages, setMessages] = useState<Message[]>(initialMessages)
  const [focusMessageId, setFocusMessageId] = useState<string | null>(null)
  const [working, setWorking] = useState(false)
  const [width, setWidth] = useState<number | null>(null)
  const [chat, setChat] = useState<string | null>('stress-session')
  const [older, setOlder] = useState(pageTurns > 0)
  const loadOlder = useCallback(async () => {
    if (deaf) throw new Error('no answer')
    await new Promise((resolve) => setTimeout(resolve, 250))
    setMessages((current) =>
      current[0]?.id === `user-${initialTurns - pageTurns}`
        ? [...range(0, initialTurns - pageTurns), ...current]
        : current,
    )
    setOlder(false)
  }, [])

  const stepRef = useRef<StepToMessage>(null)
  const followEndRef = useRef<() => void>(null)
  const findRef = useRef<() => void>(null)
  const shown = useRef(messages)
  useEffect(() => {
    shown.current = messages
  }, [messages])

  useEffect(() => {
    let nextTail = initialTurns
    let nextHead = -1
    const patchCalls = (
      match: (message: FunctionCallMessage) => boolean,
      patch: Partial<FunctionCallMessage>,
    ) =>
      setMessages((current) =>
        current.map((message) =>
          message.role === 'function-call' && match(message)
            ? { ...message, ...patch }
            : message,
        ),
      )
    window.__transcript = {
      append(turns) {
        const added = range(nextTail, turns)
        nextTail += turns
        setMessages((current) => [...current, ...added])
      },
      prepend(turns) {
        const added = range(nextHead - turns + 1, turns)
        nextHead -= turns
        setMessages((current) => [...added, ...current])
      },
      prependCalls(id, calls) {
        const added = Array.from({ length: calls }, (_, position) =>
          call(`${id}-${position}`),
        )
        setMessages((current) => [...added, ...current])
      },
      startBatch(id, calls) {
        setMessages((current) => [
          ...current,
          ...Array.from({ length: calls }, (_, position) =>
            call(`${id}-${position}`, { running: true, output: undefined }),
          ),
        ])
      },
      settleBatch(id) {
        patchCalls((message) => message.id.startsWith(`${id}-`), {
          running: false,
          pendingApproval: false,
          output: { ok: true },
        })
      },
      stream(text) {
        setMessages((current) => {
          const last = current[current.length - 1]
          return last?.role === 'assistant' && last.streaming
            ? [
                ...current.slice(0, -1),
                { ...last, content: last.content + text },
              ]
            : [
                ...current,
                {
                  id: `stream-${nextTail++}`,
                  role: 'assistant',
                  content: text,
                  stopReason: 'end',
                  streaming: true,
                  createdAt: 0,
                },
              ]
        })
      },
      finishStream() {
        setMessages((current) =>
          current.map((message) =>
            message.role === 'assistant' && message.streaming
              ? { ...message, streaming: false }
              : message,
          ),
        )
      },
      focus: setFocusMessageId,
      setWorking,
      resize: setWidth,
      show: setChat,
      remove(id) {
        setMessages((current) => current.filter((m) => m.id !== id))
      },
      messages: () => shown.current,
      find: () => findRef.current?.(),
      step: (delta) => stepRef.current?.(delta),
      rewrite(text) {
        setMessages((current) =>
          current.map((message) =>
            message.role === 'assistant' && message.streaming
              ? { ...message, content: text }
              : message,
          ),
        )
      },
      holdCall(id) {
        patchCalls((message) => message.id === id, {
          running: false,
          pendingApproval: true,
          sessionId: 'stress-session',
          output: undefined,
        })
      },
      send(text) {
        followEndRef.current?.()
        setMessages((current) => [
          ...current,
          {
            id: `sent-${current.length}`,
            role: 'user',
            content: text,
            createdAt: Date.now(),
          },
        ])
      },
      holdForApproval(index) {
        patchCalls((message) => message.id === `call-${index}-0`, {
          pendingApproval: true,
          output: undefined,
        })
      },
    }
  }, [])

  return (
    <TooltipProvider>
      <div
        className="@container flex h-screen w-(--pane-width) min-h-0 flex-col"
        style={
          {
            '--pane-width': width === null ? '100%' : `${width}px`,
          } as CSSProperties
        }
      >
        {chat === null ? null : (
          <Chat
            key={chat}
            // As the console opens every chat.
            density="dock"
            loadOlder={loadOlder}
            findRef={findRef}
            stepRef={stepRef}
            followEndRef={followEndRef}
            sessionId={chat}
            messages={messages}
            turnVisualPhase={working ? 'calling' : 'idle'}
            focusMessageId={focusMessageId}
            onFocusMessageHandled={() => setFocusMessageId(null)}
            history={
              hasMore || older
                ? { hasMore: true, loadingOlder: false, error: undefined }
                : undefined
            }
            onResolveApproval={resolveApproval}
          />
        )}
      </div>
    </TooltipProvider>
  )
}

const HOUR_MS = 3_600_000

/** Mostly plain chats, a parent with live and finished sub-agents every tenth. */
function sidebarChats(count: number): Conversation[] {
  const now = Date.now()
  return Array.from({ length: count }, (_, index) => {
    const base: Conversation = {
      id: `chat-${index}`,
      title: `Chat ${index} about something long enough to fade`,
      model: null,
      messages: [],
      hydrated: true,
      workingDir: `/work/project-${index % 7}`,
      createdAt: now - index * HOUR_MS,
      updatedAt: now - index * HOUR_MS,
    }
    if (index % 10 !== 9 || index === 0) return [base]
    return [
      base,
      ...['working', 'done', 'done'].map(
        (status, child): Conversation => ({
          ...base,
          id: `chat-${index}-sub-${child}`,
          title: `Sub-agent ${child} of chat ${index}`,
          parentId: base.id,
          status: status as Conversation['status'],
        }),
      ),
    ]
  }).flat()
}

function SidebarApp({ count }: { count: number }) {
  const [conversations, setConversations] = useState(() => sidebarChats(count))
  const [activeId, setActiveId] = useState<string | null>(null)
  useEffect(() => {
    window.__sidebar = {
      touch(id) {
        setConversations((current) =>
          current.map((c) =>
            c.id === id ? { ...c, updatedAt: Date.now() + 1000 } : c,
          ),
        )
      },
    }
  }, [])
  return (
    <TooltipProvider>
      <aside aria-label="Chats" className="flex h-screen w-75 flex-col">
        <ConversationSidebar
          conversations={conversations}
          activeId={activeId}
          onSelect={setActiveId}
          onRename={() => undefined}
          onRemove={() => undefined}
        />
      </aside>
    </TooltipProvider>
  )
}

const root = document.getElementById('root')
const sidebarCount = Number(params.get('sidebar')) || 0
if (root) {
  createRoot(root).render(
    <StrictMode>
      {sidebarCount ? <SidebarApp count={sidebarCount} /> : <App />}
    </StrictMode>,
  )
}
