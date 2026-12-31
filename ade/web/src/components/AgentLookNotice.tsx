import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { type AgentLook as Look, useAppearance } from '@/lib/appearance-prefs'
import { canKeep, keepAgentLook, undoAgentLook } from '@/lib/theme/chosen'
import { findTheme, type NotKept } from '@/lib/theme/library'
import { WHY } from '@/lib/theme/why'
import { cn } from '@/lib/utils'

const nameOf = (look: Look) => (look.theme ?? findTheme(look.id))?.name ?? 'iii'

/** What an agent changed, and the two answers to it. Nothing while no agent's
 *  look lies over the person's own. */
export function AgentLook({ className }: { className?: string }) {
  const [{ agentLook, agentChange }] = useAppearance()
  if (!agentLook) return null
  // A new change starts afresh: what failed was about the one before.
  return <Answers key={agentChange} look={agentLook} className={className} />
}

function Answers({ look, className }: { look: Look; className?: string }) {
  const [failed, setFailed] = useState<NotKept | null>(null)
  const [keeping, setKeeping] = useState(false)
  const keep = async () => {
    setKeeping(true)
    setFailed(await keepAgentLook())
    setKeeping(false)
  }
  return (
    <section
      aria-label="Look changed by an agent"
      className={cn(
        'flex min-w-0 items-center gap-2 font-sans text-sm',
        className,
      )}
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
        onClick={undoAgentLook}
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

// viewport: phone chrome — the menu bar spans the window, so the window's width
// says whether the note has room in it.

/** The same in the menu bar, which has a fixed height: it covers nothing and
 *  moves nothing, so an open approval stays where it is. */
export function AgentLookInBar() {
  return (
    <AgentLook className="mr-2 hidden max-w-80 leading-4 xl:flex [&>p]:line-clamp-2" />
  )
}

/**
 * The same as a floating note below the chat's header, where the menu bar has
 * no room for it (`hasBar`) or there is none. It is there again after a reload
 * until one of the two is pressed.
 */
export function AgentLookNotice({ hasBar = false }: { hasBar?: boolean }) {
  const [{ agentLook }] = useAppearance()
  return (
    <>
      {/* Always there: a screen reader only hears a place it knows. */}
      <span role="status" className="sr-only">
        {agentLook ? `Look changed by an agent: ${nameOf(agentLook)}` : null}
      </span>
      <AgentLook
        className={cn(
          'fixed inset-x-4 top-30 z-40 mx-auto max-w-sm rounded-lg bg-popover px-4 py-2 text-popover-foreground shadow-md ring-1 ring-popover-edge',
          hasBar && 'xl:hidden',
        )}
      />
    </>
  )
}
