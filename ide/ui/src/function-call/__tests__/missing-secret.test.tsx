import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => {
  const tag = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return {
    Badge: tag,
    Button: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
    Chip: tag,
    EmptyState: ({ title }: { title: string }) => <span>{title}</span>,
    MetaRow: tag,
    TerminalCommandLine: tag,
    TerminalStream: ({ text }: { text: string }) => <pre>{text}</pre>,
    uiClasses: { pulse: 'pulse' },
  }
})

import { createMissingSecretRenderer, lackingSecrets, openCard } from '../MissingSecret'

const call = vi.fn(async (): Promise<unknown> => ({}))
const host = { iii: { call } } as unknown as Host

function failed(names: unknown, more: Record<string, unknown> = {}) {
  const missing_secrets = { names, command: 'sh', args: ['publish.sh'], cwd: '/w' }
  const said = { exit_code: 2, stdout: 'made-up output', stderr: '', duration_ms: 1, timed_out: false }
  return {
    id: 'm',
    role: 'function-call',
    functionId: 'shell::exec',
    functionCallId: 'c1',
    sessionId: 's1',
    input: { command: 'sh', args: ['publish.sh'], cwd: '/w' },
    output: { content: [], details: { ...said, stdout_truncated: false, stderr_truncated: false, missing_secrets } },
    createdAt: 1,
    ...more,
  } as unknown as FunctionCallMessage
}
const draw = (message: FunctionCallMessage) => {
  const renderer = createMissingSecretRenderer(host)
  return {
    row: renderToStaticMarkup(renderer.tryRenderDisplay?.(message)),
    opened: renderToStaticMarkup(renderer.tryRender(message)),
  }
}

it('offers the button by the names, and nothing opens by itself', () => {
  const one = draw(failed(['SHOP_TOKEN']))
  expect(one.row).toContain('Enter SHOP_TOKEN')
  expect(one.row).not.toContain('made-up output')
  expect(one.opened).toContain('made-up output')
  // The row opens to the command's own card, with the button beside it.
  expect(createMissingSecretRenderer(host).metadata).toEqual({ display: 'beside' })
  expect(draw(failed(['A_TOKEN', 'B_KEY'])).row).toContain('Enter 2 values')
  expect(call).not.toHaveBeenCalled()
})

it('sends which call it is, and nothing it read in the result', async () => {
  const lacking = lackingSecrets(failed(['SHOP_TOKEN']))
  if (!lacking) throw new Error('nothing lacking')
  expect(await openCard(host, lacking)).toBeNull()
  expect(call.mock.calls).toEqual([
    ['harness::ask::secret-for', { session_id: 's1', function_call_id: 'c1' }, { timeoutMs: 30_000 }],
  ])
  // As the browser gets an error: the wire's object, not an `Error`.
  const fails = (code: string, message: string) => {
    const wire = JSON.stringify({ code, message })
    call.mockRejectedValueOnce({ code: 'invocation_failed', message: `handler error: ${wire}` })
    return openCard(host, lacking)
  }
  const why = 'No worker here runs commands with a secret.'
  expect(await fails('ask.no_secret_card', why)).toBe(why)
  expect(await fails('harness/state', 'made-up inside')).toBe("The card couldn't be opened. Try again.")
  call.mockRejectedValueOnce({ code: 'function_not_found', message: 'raw' })
  expect(await openCard(host, lacking)).toBe('This needs a newer harness worker.')
})

it('leaves every other call to the shell card', () => {
  for (const message of [
    failed(undefined),
    failed([]),
    failed(['not a name']),
    failed(['SHOP_TOKEN'], { functionId: 'shell::exec_bg' }),
    failed(['SHOP_TOKEN'], { running: true }),
    failed(['SHOP_TOKEN'], { pendingApproval: true }),
    failed(['SHOP_TOKEN'], { functionCallId: undefined }),
  ]) {
    expect(draw(message)).toEqual({ row: '', opened: '' })
  }
})
