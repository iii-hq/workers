/* The collapsed row's words for an `agent::<kind>` call: what it was for and
   how it ended, so a turn's list of calls reads without opening each one. The
   command, what it printed and what was searched for are in the opened row. Built
   from the same readers as the cards. Every string is cut here with
   `oneLine`, which keeps an emoji whole, so the host's own clip never cuts. */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import {
  argsOf,
  descriptionOf,
  firstText,
  isAgentToolCall,
  isExecuteCall,
  oneLine,
  parseExecute,
  parsePlan,
  resultOf,
  subagentOf,
} from './parse'

/** The host's row width: one line, 160 characters. */
const ROW_CHARS = 160

export function rowSummary(message: FunctionCallMessage): FunctionCallRowSummary | null {
  if (!isAgentToolCall(message.functionId) || message.pendingApproval) return null
  if (message.functionId === 'agent::subagent') {
    const subagent = subagentOf(message.input)
    const result = message.output === undefined ? undefined : resultOf(message.output)
    if (!subagent || result === null) return null
    const state = result === undefined ? 'working' : result.failed ? 'failed' : 'finished'
    return { title: oneLine(subagent.title, ROW_CHARS), subtitle: `sub-agent · ${state}` }
  }
  const args = argsOf(message.input)
  if (!args) return null
  const result = message.running ? null : resultOf(message.output)
  const kind = message.functionId.slice('agent::'.length)

  if (kind === 'plan') {
    if (!result) return { title: 'Plan' }
    const plan = parsePlan(result.text)
    if (!plan) return null
    return { title: 'Plan', subtitle: plan.total === 0 ? 'empty' : `${plan.done} of ${plan.total} done` }
  }

  if (isExecuteCall(message.functionId, args)) {
    const description = descriptionOf(args)
    let outcome: string | undefined
    // Some agents (Antigravity) settle a command that exited nonzero as a completed call: say it failed.
    let exited: { failed?: true } = {}
    if (result) {
      const { exitCode } = parseExecute(result.text, result.failed)
      if (exitCode !== undefined) outcome = `exit ${exitCode}`
      else if (result.failed) outcome = 'failed'
      if (exitCode !== undefined && exitCode !== 0) exited = { failed: true }
    }
    // The command and what it printed are in the opened row.
    const title = description ? oneLine(description, ROW_CHARS) : message.running ? 'Running a command' : 'Ran a command'
    return outcome ? { title, subtitle: outcome, ...exited } : { title }
  }

  const { input } = args
  const address = typeof input.url === 'string' ? shownAddress(input.url) : undefined
  // A title that is only what the call looks for or runs: the kind says more.
  const inside = [input.query, input.pattern, input.code, input.command, input.commands].flat()
  const quotes =
    inside.some((part) => typeof part === 'string' && part.trim() !== '' && args.title.includes(part.trim())) ||
    (address !== undefined && address !== input.url && args.title.includes(String(input.url)))
  const title = oneLine(args.title.trim() && !quotes ? args.title : kind, ROW_CHARS)
  const found = firstText(args.locations[0]?.path, input.path, input.file_path, input.filePath, address)
  const target = found === undefined ? undefined : oneLine(found, ROW_CHARS)
  // The outcome first, and the joined line cut again, so a long target never pushes `failed` out.
  const parts = [result?.failed ? 'failed' : undefined, target === title ? undefined : target].filter(
    (part): part is string => part !== undefined,
  )
  return parts.length > 0 ? { title, subtitle: oneLine(parts.join(' · '), ROW_CHARS) } : { title }
}

/** An address without its sign-in and its query. */
function shownAddress(url: string): string | undefined {
  try {
    const { protocol, host, pathname } = new URL(url)
    return `${protocol}//${host}${pathname === '/' ? '' : pathname}`
  } catch {
    return undefined
  }
}
