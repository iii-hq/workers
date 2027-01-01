import {
  type ComponentProps,
  type MouseEvent,
  type ReactNode,
  useId,
  useLayoutEffect,
  useState,
} from 'react'
import { UsageFooter } from '@/components/chat/UsageFooter'
import { PartQuestion } from '@/components/parts/PartQuestion'
import { Button } from '@/components/shadcn/button'
import type { ConversationSidebar } from '@/components/sidebar/ConversationSidebar'
import { UndoNotice } from '@/components/sidebar/UndoNotice'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import { usePart } from '@/hooks/use-part-choices'
import {
  chatLists,
  chooseChatList,
  markPartDrawn,
  markPartThrew,
  partThrew,
  type RegisteredChatList,
} from '@/lib/chat-parts'
import { partKinds } from '@/lib/parts/kinds'
import { ListTop } from './ListTop'
import { NeedsYouLine } from './NeedsYouLine'
import { useLoadedList } from './use-loaded-list'
import { useWaitingForPerson } from './use-waiting-for-person'
import { UnsentChats } from './UnsentChats'
import { WorkerList } from './WorkerList'

export type ListProps = ComponentProps<typeof ConversationSidebar>

/**
 * The place of the chat list. The ADE's own list draws it unless the person
 * chose another, and stands in when that one is missing, late or broken.
 */
export function ChatListPart(props: ListProps) {
  const { offers, wanted } = usePart(chatLists)
  const part = offers.find((list) => list.key === wanted)
  return (
    <>
      {part && 'Component' in part ? (
        <part.Component {...props} />
      ) : (
        <ChosenList key={wanted} chosen={wanted} part={part} {...props} />
      )}
      <PartQuestion kinds={partKinds} />
    </>
  )
}

/** The list whose code is always there, in place of one that isn't. */
function StandIn(props: ListProps) {
  const own = usePart(chatLists).offers.find(
    (list) => list.key === chatLists.standIn,
  )
  return own && 'Component' in own ? <own.Component {...props} /> : null
}

function ChosenList({
  chosen,
  part,
  ...props
}: ListProps & { chosen: string; part: RegisteredChatList | undefined }) {
  const { state, retry } = useLoadedList(chosen, part)
  const waiting = useWaitingForPerson(props.conversations)
  // Of which version of the code; new code draws again by itself.
  const [broken, setBroken] = useState<number>()
  /** What threw before this place was there: not tried again by itself. */
  const [threw, setThrew] = useState(() => partThrew(chosen))
  /** Of which version: it drew nothing but its wait, and goes on out of sight. */
  const [stuck, setStuck] = useState<number>()
  // New code draws in a place of its own: the old one takes only its own mark.
  const place = `${useId()}${state.is === 'ready' ? state.version : ''}`
  const name = part?.title ?? 'The chat list you chose'
  const isBroken =
    state.is === 'ready' &&
    (state.version === broken || threw === state.revision)
  const why =
    state.is === 'hung'
      ? `${name} didn't finish drawing last time.`
      : state.is === 'failed'
        ? `${name} couldn't be loaded.`
        : state.is === 'late'
          ? part
            ? `${name} is still loading.`
            : `${name} isn't running.`
          : isBroken
            ? `${name} stopped working.`
            : state.is === 'ready' && state.version === stuck
              ? `${name} is still loading.`
              : null
  return (
    <>
      {/* Here before its words, so that a screen reader says them. */}
      <div role="status" className="sr-only">
        {why ? `${why} This is the ADE's own list.` : ''}
      </div>
      {why ? (
        <>
          <StandIn {...props} />
          <StandInNotice
            why={why}
            onRetry={
              part
                ? () => {
                    setStuck(undefined)
                    setBroken(undefined)
                    setThrew(undefined)
                    retry()
                  }
                : undefined
            }
          />
        </>
      ) : (
        <>
          <ListTop {...props} />
          <NeedsYouLine waiting={waiting.mains} {...props} />
          <UnsentChats {...props} />
        </>
      )}
      {part && state.is === 'ready' && !isBroken ? (
        <div className={why ? 'hidden' : 'flex min-h-0 flex-1 flex-col'}>
          <ErrorBoundary
            key={state.version}
            fallback={() => (
              <Broke
                onBroke={() => {
                  // It came back from drawing: it didn't hang.
                  markPartDrawn(chosen, place)
                  markPartThrew(chosen, state.revision)
                  setBroken(state.version)
                }}
              />
            )}
          >
            <WorkerList
              part={part}
              Body={state.Body}
              revision={state.revision}
              place={place}
              waiting={waiting.all}
              onDrawn={() => setStuck(undefined)}
              onStuck={() => setStuck(state.version)}
              {...props}
            />
          </ErrorBoundary>
        </div>
      ) : why ? null : (
        <div className="min-h-0 flex-1" aria-busy="true" />
      )}
      {why ? null : (
        <>
          <UndoNotice />
          <UsageFooter notice={props.notice} />
        </>
      )}
    </>
  )
}

/** Says so before the empty place is painted. */
function Broke({ onBroke }: { onBroke: () => void }): ReactNode {
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, for the draw that threw.
  useLayoutEffect(() => onBroke(), [])
  return null
}

/** Its buttons go with a click; the focus goes to the list's search then. */
function keepFocus(event: MouseEvent<HTMLElement>) {
  const place = event.currentTarget.closest('aside') ?? document
  requestAnimationFrame(() =>
    place
      .querySelector<HTMLElement>('[aria-label="Search and commands"]')
      ?.focus(),
  )
}

function StandInNotice({
  why,
  onRetry,
}: {
  why: string
  onRetry?: () => void
}) {
  return (
    <div className="flex flex-col gap-1 border-t border-border px-4 py-2 text-xs text-ink-faint">
      <span>{why} This is the ADE's own list.</span>
      <span className="flex gap-1">
        {onRetry ? (
          <Button
            variant="quiet"
            size="xs"
            onClick={(event) => {
              keepFocus(event)
              onRetry()
            }}
          >
            Try again
          </Button>
        ) : null}
        <Button
          variant="quiet"
          size="xs"
          onClick={(event) => {
            keepFocus(event)
            chooseChatList(chatLists.standIn)
          }}
        >
          Keep this one
        </Button>
      </span>
    </div>
  )
}
