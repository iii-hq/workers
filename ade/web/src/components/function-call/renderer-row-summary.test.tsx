/**
 * `rowSummary` — an injected renderer's words for the collapsed row of a call
 * it claims (types/injectable-ui.ts). The title replaces the function id, the
 * subtitle replaces the line under it; the agent's description, a pending
 * approval and a gate denial still win. Pinned on the collapsed card's
 * server-rendered HTML, the same way `redact-raw.test.tsx` mounts an injected
 * renderer (`@/lib/ui-slots` mocked: `useSyncExternalStore` would hand back
 * the empty server snapshot under `renderToStaticMarkup`).
 */

import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { RegisteredRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { FunctionCallCard } from './FunctionCallCard'

const { injected } = vi.hoisted(() => ({
  injected: [] as RegisteredRenderer[],
}))

vi.mock('@/lib/ui-slots', () => ({
  useExtRenderers: () => injected,
}))

const FN = 'agent::execute'

function register(renderer: Partial<FunctionCallRenderer>) {
  injected.push({
    scope: 'acp-client',
    path: 'acp-client/page.js',
    renderer: {
      id: 'acp-client/page.js#test',
      isMatch: (functionId) => functionId === FN,
      tryRender: () => null,
      ...renderer,
    },
  })
}

const OK = { content: [{ type: 'text', text: 'done' }], details: null }
const FAILED = {
  error: {
    kind: 'function_error',
    message: '``` Exit code 1 {',
    content: [],
  },
}

function message(
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage {
  return {
    id: 'm1',
    role: 'function-call',
    functionId: FN,
    createdAt: 0,
    input: { title: 'make', kind: 'execute', input: { command: 'make' } },
    output: OK,
    durationMs: 12,
    ...extra,
  }
}

function collapsedHtml(extra: Partial<FunctionCallMessage> = {}): string {
  return renderToStaticMarkup(<FunctionCallCard message={message(extra)} />)
}

/** The inner text of the row's title element. */
function titleOf(html: string): string {
  const match = /class="chat-tool-row__title"[^>]*>([\s\S]*?)<\/div>/.exec(html)
  return (match?.[1] ?? '').replace(/<[^>]+>/g, '')
}

beforeEach(() => {
  injected.length = 0
})
afterEach(() => {
  vi.restoreAllMocks()
})

describe('rowSummary', () => {
  it('a summary names the row instead of the function id', () => {
    register({
      rowSummary: () => ({ title: 'ls -la', subtitle: '12 files in src' }),
    })
    const html = collapsedHtml()
    expect(titleOf(html)).toBe('ls -la')
    // The row cuts a long title with an ellipsis: hovering shows the text the row cut.
    expect(html).toContain('title="ls -la">ls -la</span>')
    expect(html).toContain(
      '<span data-mono="true" title="12 files in src">12 files in src</span>',
    )
  })

  it('says an exit code as an outcome: a check for 0, red words for the rest', () => {
    register({
      rowSummary: () => ({ title: 'make', subtitle: 'exit 0 · 3 targets' }),
    })
    const passed = collapsedHtml()
    expect(passed).toContain('d="m5 12 4 4L19 6"')
    expect(passed).toContain('title="3 targets">3 targets</span>')
    expect(passed).not.toContain('exit 0')

    injected.length = 0
    register({
      rowSummary: () => ({ title: 'make', subtitle: 'exit 2', failed: true }),
    })
    expect(collapsedHtml()).toContain('data-tone="alert">Exited 2</span>')
  })

  it('a call whose result is not fetched yet has its summary', () => {
    const rowSummary = vi.fn(({ output }: FunctionCallMessage) => ({
      title: 'make',
      subtitle: JSON.stringify(output).includes('"error"') ? 'failed' : 'ok',
    }))
    register({ rowSummary })
    const unread = { unloaded: true, output: undefined }
    expect(titleOf(collapsedHtml(unread))).toBe('make')
    expect(collapsedHtml(unread)).toContain('title="ok">ok</span>')
    const failed = collapsedHtml({ ...unread, failed: true })
    expect(failed).toContain('data-tone="alert">Failed</span>')
    // Nor are its arguments: there is nothing to name it by.
    rowSummary.mockClear()
    const html = collapsedHtml({ ...unread, input: undefined })
    expect(titleOf(html)).toBe(FN)
    expect(rowSummary).not.toHaveBeenCalled()
  })

  it('a summary line is mono under a description', () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'make all' }) })
    const html = collapsedHtml({ description: 'Build it' })
    expect(html).toContain(
      '<span data-mono="true" title="make all">make all</span>',
    )
  })

  it("a summary line replaces a failed call's error digest", () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'exit 1' }) })
    const html = collapsedHtml({ output: FAILED })
    expect(html).toContain('data-tone="alert">Exited 1</span>')
    expect(html).not.toContain('Exit code 1')
    expect(html).toContain('data-function-status="error"')
  })

  it('a summary that says the settled call failed shows the error status', () => {
    register({
      rowSummary: () => ({ title: 'make', subtitle: 'exit 1', failed: true }),
    })
    const html = collapsedHtml()
    expect(html).toContain('data-function-status="error"')
    expect(html).toContain('data-status="error"')
    expect(html).toContain('data-tone="alert">Exited 1</span>')
  })

  it('a failed summary leaves a pending or running row alone', () => {
    register({
      rowSummary: () => ({ title: 'make', subtitle: 'exit 1', failed: true }),
    })
    expect(
      collapsedHtml({ pendingApproval: true, output: undefined }),
    ).toContain('data-function-status="pending"')
    expect(collapsedHtml({ running: true, output: undefined })).toContain(
      'data-function-status="running"',
    )
  })

  it('a failed summary keeps a gate denial a denial', () => {
    register({
      rowSummary: () => ({ title: 'make', subtitle: 'exit 1', failed: true }),
    })
    const html = collapsedHtml({
      output: {
        error: {
          kind: 'denied',
          details: { status: 'denied', denied_by: 'policy', reason: 'no' },
        },
      },
    })
    expect(html).toContain('Denied by policy')
    expect(html).not.toContain('Exited 1')
  })

  it('a summary with no line shows no digest', () => {
    register({ rowSummary: () => ({ title: 'make' }) })
    const html = collapsedHtml({ output: FAILED })
    expect(html).not.toContain('Exit code')
    expect(html).not.toContain('kind: &quot;execute&quot;')
    expect(html).toContain('data-visible="false"')
  })

  it("the agent's description still wins the title", () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'make all' }) })
    const html = collapsedHtml({ description: 'Build it' })
    expect(titleOf(html)).toBe('Build it')
    expect(html).not.toContain('title="make"')
    expect(html).toContain('>make all</span>')
  })

  it('a gate denial keeps its line', () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'exit 1' }) })
    const html = collapsedHtml({
      output: {
        error: {
          kind: 'denied',
          details: { status: 'denied', denied_by: 'policy', reason: 'no' },
        },
      },
    })
    expect(html).toContain('Denied by policy')
    expect(html).not.toContain('Exited 1')
  })

  it('a pending approval keeps its line', () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'exit 1' }) })
    const html = collapsedHtml({ pendingApproval: true, output: undefined })
    expect(html).toContain('Waiting for your approval')
    expect(html).not.toContain('Exited 1')
  })

  it("a throwing summary keeps the host's row", () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    register({
      rowSummary: () => {
        throw new Error('x')
      },
    })
    const html = collapsedHtml()
    expect(titleOf(html)).toContain('execute')
    expect(html).toContain('kind: &quot;execute&quot;')
    expect(
      error.mock.calls.some((call) =>
        String(call[0]).includes('rowSummary of'),
      ),
    ).toBe(true)
  })

  it("a summary whose title getter throws keeps the host's row", () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    register({
      rowSummary: () => ({
        get title(): string {
          throw new Error('x')
        },
      }),
    })
    const html = collapsedHtml()
    expect(titleOf(html)).toContain('execute')
    expect(html).toContain('kind: &quot;execute&quot;')
    expect(
      error.mock.calls.some((call) =>
        String(call[0]).includes('rowSummary of'),
      ),
    ).toBe(true)
  })

  it('a claimer with no usable summary hands the row to the next one', () => {
    register({ rowSummary: () => null })
    register({ rowSummary: () => ({ title: ' ' }) })
    register({ rowSummary: () => ({ title: 'second' }) })
    expect(titleOf(collapsedHtml())).toBe('second')
  })

  it('the summary sees the redacted message', () => {
    register({
      redactRaw: (value) =>
        JSON.parse(JSON.stringify(value ?? null).replaceAll('SECRET', 'MASK')),
      rowSummary: (m) => ({ title: JSON.stringify(m.input) }),
    })
    const html = collapsedHtml({
      input: { title: 'SECRET', kind: 'execute', input: {} },
    })
    expect(html).not.toContain('SECRET')
    expect(html).toContain('MASK')
  })

  it('a renderer that does not claim the id is not asked', () => {
    const rowSummary = vi.fn(() => ({ title: 'x' }))
    register({ isMatch: () => false, rowSummary })
    collapsedHtml()
    expect(rowSummary).not.toHaveBeenCalled()
  })
})

describe('a credential in a collapsed row', () => {
  it.each<
    [
      where: string,
      extra: Partial<FunctionCallMessage>,
      summary: { title: string; subtitle?: string } | null,
      shown: string,
    ]
  >([
    [
      "the arguments' line, also where its cut falls inside the value",
      { input: { command: `make release API_KEY='${'hunter2'.repeat(9)}'` } },
      null,
      'command: &quot;make release API_KEY=•••&quot;',
    ],
    [
      "the arguments' line, where the argument's own name says what it is",
      { input: { password: 'hunter2', passcode: 1234, auth: 'none', n: 5 } },
      null,
      'password: &quot;•••&quot;, passcode: •••, auth: &quot;none&quot;, n: 5',
    ],
    [
      "a renderer's title",
      {},
      { title: 'API_KEY=hunter2 make' },
      'title="API_KEY=••• make">API_KEY=••• make</span>',
    ],
    [
      "a renderer's title that puts two lines in one",
      {},
      { title: 'grep -q ready log\ndeploy --token hunter2' },
      '>grep -q ready log deploy --token •••</span>',
    ],
    [
      "a renderer's line under a description",
      { description: 'Build it' },
      { title: 'make', subtitle: 'curl -u me:hunter2 x.dev' },
      'title="curl -u me:••• x.dev">curl -u me:••• x.dev</span>',
    ],
    [
      "the call's own description",
      { description: 'Running API_KEY=hunter2 make' },
      null,
      'Running API_KEY=••• make',
    ],
    [
      'the reason of a failure',
      { output: { error: { message: 'no answer from /?token=hunter2' } } },
      null,
      'title="no answer from /?token=•••">no answer from /?token=•••</span>',
    ],
    [
      'the reason of a denial',
      {
        output: {
          error: {
            kind: 'denied',
            details: {
              status: 'denied',
              denied_by: 'policy',
              reason: 'no API_KEY=hunter2 make here',
            },
          },
        },
      },
      null,
      '>Denied by policy · no API_KEY=••• make here</span>',
    ],
  ])('is left out of %s', (_where, extra, summary, shown) => {
    if (summary) register({ rowSummary: () => summary })
    const html = collapsedHtml(extra)
    expect(html).toContain(shown)
    expect(html).not.toContain('hunter2')
  })

  it('is whole while the call waits for approval', () => {
    register({ rowSummary: () => ({ title: 'API_KEY=hunter2 make' }) })
    const waiting = { pendingApproval: true, output: undefined }
    expect(titleOf(collapsedHtml(waiting))).toBe('API_KEY=hunter2 make')
    const description = 'Running API_KEY=hunter2 make'
    expect(titleOf(collapsedHtml({ ...waiting, description }))).toBe(
      `Agent says: ${description}`,
    )
  })

  it('is whole in the opened call', () => {
    const html = renderToStaticMarkup(
      <FunctionCallCard
        message={message({
          input: { command: 'API_KEY=hunter2 make' },
          description: 'Running TOKEN=hunter3 make',
        })}
        defaultOpen
      />,
    )
    expect(html).toContain('chat-tool-row__body')
    expect(html).toContain('API_KEY=hunter2 make')
    expect(html).toContain('Running TOKEN=hunter3 make')
  })
})
