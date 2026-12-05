/* One renderer for every `agent::<kind>` call the acp-client worker writes.
   `null` keeps the console's generic card: a call it does not claim, a
   pending approval (the approval bar stays the host's), arguments that are
   not an object, a settled output in neither result shape, a plan text it
   cannot read. The gates run before any element is created. */

import type { FunctionCallMessage, FunctionCallRenderer } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { ExecuteCard, FunctionIdLabel, PlanCard, ToolCard } from './cards'
import { argsOf, isAgentToolCall, isExecuteCall, parsePlan, resultOf } from './parse'
import { rowSummary } from './summary'

function render(message: FunctionCallMessage, running: boolean): ReactNode | null {
  if (!isAgentToolCall(message.functionId) || message.pendingApproval) return null
  const args = argsOf(message.input)
  if (!args) return null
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

export function createAgentCallRenderer(): FunctionCallRenderer {
  return {
    id: 'acp-client/page.js#agent-call',
    isMatch: isAgentToolCall,
    tryRender: (message) => render(message, message.running === true),
    tryRenderRunning: (message) => render(message, true),
    FunctionIdLabel,
    // Refuses another worker's id and a pending approval itself.
    rowSummary,
  }
}
