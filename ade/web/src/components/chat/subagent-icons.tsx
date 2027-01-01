import { AgentSymbol } from '@iii-dev/console-ui/agent-symbol'
import type { LucideProps } from '@iii-workers/icons'
import { type ComponentType, forwardRef } from 'react'
import type { SubagentIcon } from '@/types/chat'

/** One token's mark as a Lucide-shaped component (`size`, `className`, `strokeWidth`, aria props). */
function symbolFor(token: SubagentIcon): ComponentType<LucideProps> {
  const Mark = forwardRef<SVGSVGElement, LucideProps>((props, ref) => (
    <AgentSymbol ref={ref} icon={token} {...props} />
  ))
  Mark.displayName = `AgentSymbol.${token}`
  return Mark
}

/**
 * The glyph for each harness icon token: the shared agent marks, so a spawn
 * row, a sidebar entry, the composer's picker and the Directory all show
 * the same face for one agent.
 */
export const SUBAGENT_ICON_COMPONENTS: Record<
  SubagentIcon,
  ComponentType<LucideProps>
> = {
  agent: symbolFor('agent'),
  code: symbolFor('code'),
  search: symbolFor('search'),
  terminal: symbolFor('terminal'),
  database: symbolFor('database'),
  test: symbolFor('test'),
  review: symbolFor('review'),
  docs: symbolFor('docs'),
  design: symbolFor('design'),
}
