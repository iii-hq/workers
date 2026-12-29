import { AgentSymbol } from '@iii-dev/console-ui/agent-symbol'

/** The mark for an avatar token (`agent`, `code`, …): the shared agent
 * symbol the composer, the chat and the sidebar render for the same token.
 * An unknown or empty token shows the spark. */
export function TokenIcon({ token, className }: { token: string; className?: string }) {
  return <AgentSymbol icon={token} className={className} />
}
