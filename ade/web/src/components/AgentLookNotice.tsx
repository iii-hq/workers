import { type RefObject, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { type AgentLook as Look, useAppearance } from '@/lib/appearance-prefs'
import {
  keepAgentRows,
  undoAgentRows,
  useAgentRows,
} from '@/lib/sidebar-row-layout-store'
import { canKeep, keepAgentLook, undoAgentLook } from '@/lib/theme/chosen'
import { findTheme, type NotKept } from '@/lib/theme/library'
import { WHY } from '@/lib/theme/why'
import { cn } from '@/lib/utils'

const nameOf = (look: Look) => (look.theme ?? findTheme(look.id))?.name ?? 'iii'

interface LineProps {
  className?: string
  /** After Undo or Keep did it: the button pressed is gone with its line, and
   *  the focus has to go somewhere. */
  onAnswered?: () => void
}

const LINE = 'flex min-w-0 items-center gap-2 font-sans text-sm'

/** What an agent changed, and the two answers to it. Nothing while no agent's
 *  look lies over the person's own. */
export function AgentLook(props: LineProps) {
  const [{ agentLook, agentChange }] = useAppearance()
  if (!agentLook) return null
  // A new change starts afresh: what failed was about the one before.
  return <Answers key={agentChange} look={agentLook} {...props} />
}

function Answers({ look, className, onAnswered }: LineProps & { look: Look }) {
  const [failed, setFailed] = useState<NotKept | null>(null)
  const [keeping, setKeeping] = useState(false)
  const keep = async () => {
    setKeeping(true)
    const why = await keepAgentLook()
    setFailed(why)
    setKeeping(false)
    if (!why) onAnswered?.()
  }
  return (
    <section
      aria-label="Look changed by an agent"
      className={cn(LINE, className)}
    >
      {failed ? (
        <p role="alert" className="min-w-0 flex-1 text-xs text-alert">
          It wasn’t kept. {WHY[failed]}
        </p>
      ) : (
        <p className="min-w-0 flex-1 [overflow-wrap:anywhere]">
          Look by an agent: <bdi className="font-medium">{nameOf(look)}</bdi>
        </p>
      )}
      <Button
        type="button"
        size="sm"
        variant="secondary"
        onClick={() => {
          undoAgentLook()
          onAnswered?.()
        }}
      >
        Undo
      </Button>
      {canKeep(look) ? (
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={keeping}
          onClick={() => void keep()}
        >
          Keep
        </Button>
      ) : null}
    </section>
  )
}

/** The same for how an agent arranged the chat rows, with its own answers. */
export function AgentRows({ className, onAnswered }: LineProps) {
  if (!useAgentRows().rows) return null
  const answer = (act: () => void) => () => {
    act()
    onAnswered?.()
  }
  return (
    <section
      aria-label="Chat rows arranged by an agent"
      className={cn(LINE, className)}
    >
      <p className="min-w-0 flex-1 [overflow-wrap:anywhere]">
        Chat rows arranged by an agent
      </p>
      <Button
        type="button"
        size="sm"
        variant="secondary"
        onClick={answer(undoAgentRows)}
      >
        Undo
      </Button>
      <Button
        type="button"
        size="sm"
        variant="ghost"
        onClick={answer(keepAgentRows)}
      >
        Keep
      </Button>
    </section>
  )
}

/** After an answer the focus goes to the line that is left, if there is one
 *  and the person hasn't put it elsewhere. */
function useNextLine(): [RefObject<HTMLDivElement | null>, () => void] {
  const lines = useRef<HTMLDivElement>(null)
  const focusNext = () => {
    requestAnimationFrame(() => {
      const { activeElement, body } = document
      if (activeElement && activeElement !== body) return
      lines.current?.querySelector('button')?.focus()
    })
  }
  return [lines, focusNext]
}

/** The same in the menu bar, which has a fixed height: it covers nothing and
 *  moves nothing, so an open approval stays where it is. There is room for one
 *  line: the newer change, and the other once that one is answered. */
export function AgentLookInBar() {
  const [{ agentLook, agentChange }] = useAppearance()
  const { rows, look } = useAgentRows()
  const [lines, onAnswered] = useNextLine()
  if (!agentLook && !rows) return null
  const Newer =
    rows && (!agentLook || look === agentChange) ? AgentRows : AgentLook
  return (
    <div ref={lines} className="hidden xl:contents">
      <Newer
        onAnswered={onAnswered}
        className="mr-2 max-w-80 leading-4 [&>p]:line-clamp-2"
      />
    </div>
  )
}

const CARD =
  'rounded-lg bg-popover px-4 py-2 text-popover-foreground shadow-md ring-1 ring-popover-edge'

/**
 * The same as a floating note below the chat's header, where the menu bar has
 * no room for it (`hasBar`) or there is none. It is there again after a reload
 * until one of the two is pressed.
 */
export function AgentLookNotice({ hasBar = false }: { hasBar?: boolean }) {
  const [{ agentLook }] = useAppearance()
  const { rows, change } = useAgentRows()
  const [lines, onAnswered] = useNextLine()
  return (
    <>
      {/* Always there: a screen reader only hears a place it knows. One for
          each, so that a change of one doesn't read out both. */}
      <span role="status" className="sr-only">
        {agentLook ? `Look changed by an agent: ${nameOf(agentLook)}` : null}
      </span>
      <span role="status" className="sr-only">
        {/* The same words for the next change are said again. */}
        {rows ? <span key={change}>Chat rows arranged by an agent</span> : null}
      </span>
      {agentLook || rows ? (
        <div
          ref={lines}
          className={cn(
            'fixed inset-x-4 top-30 z-40 mx-auto flex max-w-sm flex-col gap-2',
            hasBar && 'xl:hidden',
          )}
        >
          <AgentLook className={CARD} onAnswered={onAnswered} />
          <AgentRows className={CARD} onAnswered={onAnswered} />
        </div>
      ) : null}
    </>
  )
}
