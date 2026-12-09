/* One renderer for every `agent::<kind>` call the acp-client worker writes.
   `null` keeps the console's generic card: a call it does not claim, a
   pending approval (the approval bar stays the host's), arguments that are
   not an object, a settled output in neither result shape, a plan text it
   cannot read. The gates run before any element is created. A sub-agent's
   card runs until its result comes, which may be turns later, so its output
   alone says whether it still runs. */

import type { FunctionCallMessage, FunctionCallRenderer } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { ExecuteCard, FunctionIdLabel, PlanCard, SubagentCard, ToolCard } from './cards'
import { argsOf, isAgentToolCall, isExecuteCall, parsePlan, resultOf, subagentOf } from './parse'
import { rowSummary } from './summary'

type Open = (sessionId: string) => void

function render(message: FunctionCallMessage, running: boolean, open?: Open): ReactNode | null {
  if (!isAgentToolCall(message.functionId) || message.pendingApproval) return null
  if (message.functionId === 'agent::subagent') {
    const subagent = subagentOf(message.input)
    const result = message.output === undefined ? undefined : resultOf(message.output)
    if (!subagent || result === null) return null
    return <SubagentCard subagent={subagent} result={result} open={open} />
  }
  const args = argsOf(message.input)
  if (!args) return null
  // No output is not proof of running: a restart leaves a call with none for good.
  const result = running ? undefined : resultOf(message.output)
  if (result === null) return null
  const kind = message.functionId.slice('agent::'.length)
  if (kind === 'plan' && result) {
    const plan = parsePlan(result.text)
    return plan ? <PlanCard plan={plan} /> : null
  }
  if (isExecuteCall(message.functionId, args)) return <ExecuteCard args={args} result={result} />
  return <ToolCard kind={kind} args={args} result={result} />
}

/** `open` opens a session's conversation: a sub-agent card links to its own. */
export function createAgentCallRenderer(open?: Open): FunctionCallRenderer {
  return {
    id: 'acp-client/page.js#agent-call',
    isMatch: isAgentToolCall,
    tryRender: (message) => render(message, message.running === true, open),
    tryRenderRunning: (message) => render(message, true, open),
    FunctionIdLabel,
    // Refuses another worker's id and a pending approval itself.
    rowSummary,
  }
}
