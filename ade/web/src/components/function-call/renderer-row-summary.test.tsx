/**
 * `rowSummary` — an injected renderer's words for the collapsed row of a call
 * it claims (types/injectable-ui.ts). The title replaces the function id, the
 * and the agent's description, the subtitle replaces the line under it; a
 * pending approval and a gate denial keep theirs. Pinned on the collapsed card's
 * server-rendered HTML, the same way `redact-raw.test.tsx` mounts an injected
 * renderer (`@/lib/ui-slots` mocked: `useSyncExternalStore` would hand back
 * the empty server snapshot under `renderToStaticMarkup`).
 */

import {
  actionTitle,
  callState,
  intentTitle,
} from '@iii-dev/console-ui/row-words'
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
    register({ rowSummary: () => ({ title: 'ls -la', subtitle: 'exit 0' }) })
    const html = collapsedHtml()
    expect(titleOf(html)).toBe('ls -la')
    // The row cuts a long title with an ellipsis: hovering shows the text the row cut.
    expect(html).toContain('title="ls -la">ls -la</span>')
    expect(html).toContain(
      '<span data-mono="true" title="exit 0">exit 0</span>',
    )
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
    expect(failed).toContain('title="failed">failed</span>')
    // Nor are its arguments: there is nothing to name it by.
    rowSummary.mockClear()
    const html = collapsedHtml({ ...unread, input: undefined })
    expect(titleOf(html)).toBe(FN)
    expect(rowSummary).not.toHaveBeenCalled()
  })

  it('a summary line is mono under a description', () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'exit 0' }) })
    const html = collapsedHtml({ description: 'Build it' })
    expect(html).toContain(
      '<span data-mono="true" title="exit 0">exit 0</span>',
    )
  })

  it("a summary line replaces a failed call's error digest", () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'exit 1' }) })
    const html = collapsedHtml({ output: FAILED })
    expect(html).toContain('exit 1')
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
    expect(html).toContain('exit 1')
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
    expect(html).not.toContain('exit 1')
  })

  it('a summary with no line shows no digest of the arguments', () => {
    register({ rowSummary: () => ({ title: 'make' }) })
    const html = collapsedHtml()
    expect(html).not.toContain('kind: &quot;execute&quot;')
    expect(html).toContain('data-visible="false"')
  })

  it('a failed call whose summary has no line still says why', () => {
    register({ rowSummary: () => ({ title: 'Failed to make' }) })
    const html = collapsedHtml({ output: FAILED, description: 'Build it' })
    expect(titleOf(html)).toBe('Failed to make')
    expect(html).toContain('exit 1')
  })

  it("the worker's words win over the agent's, which move to the line", () => {
    register({ rowSummary: () => ({ title: 'Ran make' }) })
    const html = collapsedHtml({ description: 'Build it' })
    expect(titleOf(html)).toBe('Ran make')
    expect(html).toContain('<span title="Build it">Build it</span>')
  })

  it("a worker's own line keeps its place under its title", () => {
    register({ rowSummary: () => ({ title: 'Ran make', subtitle: 'exit 0' }) })
    const html = collapsedHtml({ description: 'Build it' })
    expect(titleOf(html)).toBe('Ran make')
    expect(html).toContain('exit 0')
    expect(html).not.toContain('Build it')
  })

  it("the agent's description names a call no worker words", () => {
    register({ rowSummary: () => null })
    expect(titleOf(collapsedHtml({ description: 'Build it' }))).toBe('Build it')
  })

  it('a declined call takes the declined wording and says who declined', () => {
    register({
      rowSummary: (m) => ({
        title: actionTitle(callState(m), ['make', 'making', 'made'], 'it'),
      }),
    })
    const html = collapsedHtml({
      output: {
        error: {
          kind: 'denied',
          details: { status: 'denied', denied_by: 'user', reason: 'no' },
        },
      },
    })
    expect(titleOf(html)).toBe('Declined to make it')
    expect(html).toContain('Denied by user')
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
    expect(html).not.toContain('exit 1')
  })

  it('a pending approval keeps its line', () => {
    register({ rowSummary: () => ({ title: 'make', subtitle: 'exit 1' }) })
    const html = collapsedHtml({ pendingApproval: true, output: undefined })
    expect(html).toContain('Waiting for your approval')
    expect(html).not.toContain('exit 1')
  })

  it('a call the turn never answered wears no tick and says so', () => {
    register({
      rowSummary: (m) => ({
        title: actionTitle(callState(m), ['delete', 'deleting', 'deleted']),
      }),
    })
    const html = collapsedHtml({ output: undefined })
    expect(titleOf(html)).toBe('Delete')
    expect(html).toContain('data-function-status="unanswered"')
    expect(html).toContain('No result: the turn ended first')
    // A sub-agent's call that was answered here has its result over there.
    const answered = collapsedHtml({
      output: undefined,
      pendingApproval: false,
    })
    expect(answered).not.toContain('No result')
    // A placeholder without a result entry never got one either.
    const placeholder = { unloaded: true, input: undefined, output: undefined }
    expect(collapsedHtml(placeholder)).toContain(
      'data-function-status="unanswered"',
    )
    expect(collapsedHtml({ ...placeholder, resultEntryId: 'e' })).toContain(
      'data-function-status="done"',
    )
  })

  it('an open row names its function before its details are there', () => {
    const html = renderToStaticMarkup(
      <FunctionCallCard
        message={message({
          unloaded: true,
          input: undefined,
          output: undefined,
          resultEntryId: 'e',
        })}
        defaultOpen
      />,
    )
    const footer = html.slice(html.indexOf('data-function-call-footer'))
    expect(footer).toContain('execute')
  })

  it('a call that waits for approval names its function', () => {
    register({ rowSummary: () => ({ title: 'Clean up' }) })
    const html = collapsedHtml({ pendingApproval: true, output: undefined })
    const footer = html.slice(html.indexOf('data-function-call-footer'))
    expect(footer).toContain('execute')
  })

  it('a pending approval also says why the agent wants it', () => {
    register({ rowSummary: () => ({ title: 'Run make' }) })
    const html = collapsedHtml({
      pendingApproval: true,
      output: undefined,
      description: 'Build it',
    })
    expect(titleOf(html)).toBe('Run make')
    expect(html).toContain('Waiting for your approval · Agent says: Build it')
  })

  describe('a call that runs a command', () => {
    const command = 'sort --key pears'
    const input = { title: command, kind: 'execute', input: { command } }
    beforeEach(() =>
      register({
        rowSummary: (m) => ({
          title: intentTitle(m, ['run', 'running', 'ran'], 'a command'),
        }),
      }),
    )

    it('has it in the opened row, not on the closed one', () => {
      for (const extra of [
        {},
        { running: true, output: undefined },
        { output: undefined },
        { description: 'Sort them' },
      ])
        expect(collapsedHtml({ input, ...extra })).not.toContain('pears')
    })

    it('has it there too when it went wrong, or without the words of its page', () => {
      const said = `on command equals "${command}"`
      const details = {
        status: 'denied',
        denied_by: 'permissions',
        reason: said,
      }
      const outputs = [
        { error: { message: `Exit code 1\n${command}` } },
        { error: command },
        { error: { message: said, details } },
        { error: { message: said, details: { error: 'hook_denied' } } },
      ]
      for (const worded of [true, false]) {
        if (!worded) injected.length = 0
        for (const output of outputs)
          expect(collapsedHtml({ input, output })).not.toContain('pears')
        // Without the words of a page the row keeps the arguments' line.
        expect(collapsedHtml({ input }).includes('pears')).toBe(!worded)
        expect(
          collapsedHtml({
            input: undefined,
            output: undefined,
            unloaded: true,
            failed: true,
          }),
        ).not.toContain('pears')
      }
    })

    it('says a long description once, cut at its end', () => {
      const html = collapsedHtml({ input, description: 'word '.repeat(60) })
      expect(titleOf(html)).toMatch(/^word .*…$/)
      expect(html).not.toContain('data-visible="true"')
    })

    it('shows all of it while it waits for approval', () => {
      const html = collapsedHtml({
        input,
        output: undefined,
        pendingApproval: true,
        description: 'Sort them',
      })
      expect(titleOf(html)).toBe('Run a command')
      expect(html).toContain(command)
    })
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
      {
        functionId: 'demo::call',
        output: { error: { message: 'no answer from /?token=hunter2' } },
      },
      null,
      'title="no answer from /?token=•••">no answer from /?token=•••</span>',
    ],
    [
      'the reason of a denial',
      {
        functionId: 'demo::call',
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
    const html = collapsedHtml({ ...waiting, description })
    expect(titleOf(html)).toBe('API_KEY=hunter2 make')
    expect(html).toContain(`Agent says: ${description}`)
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
