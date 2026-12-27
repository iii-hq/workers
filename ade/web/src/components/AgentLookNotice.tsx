import { useState } from 'react'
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

/** Marks the bar's place and the note's, one of which shows what is left. */
const PLACE = { 'data-agent-changes': '' }

/** After an answer the focus goes to the line that is left, if there is one
 *  and the person hasn't put it elsewhere. The line may have moved from the
 *  note to the bar, and what isn't shown at this width takes no focus. */
function focusNextLine() {
  requestAnimationFrame(() => {
    const isFree = () =>
      !document.activeElement || document.activeElement === document.body
    for (const button of document.querySelectorAll<HTMLElement>(
      '[data-agent-changes] button',
    )) {
      if (!isFree()) return
      button.focus()
    }
  })
}

/** The bar's line also goes when a second change comes: both stand in the note
 *  then, and the focus goes with them. */
const passFocusOn = (line: HTMLElement | null) => () => {
  if (line?.contains(document.activeElement)) focusNextLine()
}

// viewport: phone chrome — the menu bar spans the window, so the window's width
// says whether the note has room in it.

/** The same in the menu bar, which has a fixed height: it covers nothing and
 *  moves nothing, so an open approval stays where it is. It has room for one
 *  line; two stand in the note instead, so that neither Undo is out of sight. */
export function AgentLookInBar() {
  const [{ agentLook }] = useAppearance()
  const { rows } = useAgentRows()
  if (Boolean(agentLook) === Boolean(rows)) return null
  const Line = rows ? AgentRows : AgentLook
  return (
    <div {...PLACE} ref={passFocusOn} className="hidden xl:contents">
      <Line
        onAnswered={focusNextLine}
        className="mr-2 max-w-80 leading-4 [&>p]:line-clamp-2"
      />
    </div>
  )
}

const CARD =
  'rounded-lg bg-popover px-4 py-2 text-popover-foreground shadow-md ring-1 ring-popover-edge'

/**
 * The same as a floating note below the chat's header, where the menu bar has
 * no room for it (`hasBar`) or there is none. Both changes stand here, one
 * above the other, at every width. It is there again after a reload
 * until one of the two is pressed.
 */
export function AgentLookNotice({ hasBar = false }: { hasBar?: boolean }) {
  const [{ agentLook }] = useAppearance()
  const { rows, taken } = useAgentRows()
  return (
    <>
      {/* Always there: a screen reader only hears a place it knows. One for
          each, so that a change of one doesn't read out both. */}
      <span role="status" className="sr-only">
        {agentLook ? `Look changed by an agent: ${nameOf(agentLook)}` : null}
      </span>
      <span role="status" className="sr-only">
        {/* The same words for the next change are said again. */}
        {rows ? (
          <span key={taken.at(-1)}>Chat rows arranged by an agent</span>
        ) : null}
      </span>
      {agentLook || rows ? (
        <div
          {...PLACE}
          className={cn(
            'fixed inset-x-4 top-30 z-40 mx-auto flex max-w-sm flex-col gap-2',
            hasBar && !(agentLook && rows) && 'xl:hidden',
          )}
        >
          <AgentLook className={CARD} onAnswered={focusNextLine} />
          <AgentRows className={CARD} onAnswered={focusNextLine} />
        </div>
      ) : null}
    </>
  )
}
