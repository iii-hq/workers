/**
 * A result whose output was removed to save disk space: its `details` is not
 * the function's own, so no renderer gets it, and the card shows the note with
 * the call's title, arguments and exit code. Server-rendered like
 * `renderer-row-summary.test.tsx` (`@/lib/ui-slots` mocked for the same
 * reason).
 */

import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { messagesToMarkdown } from '@/lib/export-session'
import type { RegisteredRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { FunctionCallCard } from './FunctionCallCard'
import { removedOutput } from './removed-output'

const { injected } = vi.hoisted(() => ({
  injected: [] as RegisteredRenderer[],
}))

vi.mock('@/lib/ui-slots', () => ({
  useExtRenderers: () => injected,
}))

const NOTE = 'Output of shell::exec removed to save disk space: was 182 KB'

const REMOVED = {
  content: [{ type: 'text', text: `[${NOTE}]` }],
  details: {
    output_removed: { original_bytes: 186_368, at: 1, exit_code: 0 },
  },
}

function call(extra: Partial<FunctionCallMessage> = {}): FunctionCallMessage {
  return {
    id: 'm1',
    role: 'function-call',
    functionId: 'shell::exec',
    createdAt: 0,
    input: { command: 'make' },
    output: REMOVED,
    durationMs: 12,
    ...extra,
  }
}

function register(renderer: Partial<FunctionCallRenderer>) {
  injected.push({
    scope: 'ide',
    path: 'ide/page.js',
    renderer: {
      id: 'ide/page.js#test',
      isMatch: (functionId) => functionId === 'shell::exec',
      tryRender: () => null,
      ...renderer,
    },
  })
}

afterEach(() => {
  injected.length = 0
})

describe('removedOutput', () => {
  it('reads the note and the exit code', () => {
    expect(removedOutput(REMOVED)).toEqual({ note: NOTE, exitCode: 0 })
  })

  it('leaves every other output alone', () => {
    for (const output of [
      undefined,
      null,
      'text',
      { content: [], details: null },
      { content: REMOVED.content, details: { exit_code: 0 } },
      { content: [], details: { output_removed: true } },
      { error: { kind: 'function_error', details: REMOVED.details } },
    ]) {
      expect(removedOutput(output)).toBeNull()
    }
  })
})

describe('a call whose output was removed', () => {
  it('shows the note in place of the response, with the arguments', () => {
    const html = renderToStaticMarkup(
      <FunctionCallCard message={call()} defaultOpen />,
    )
    expect(html).toContain('data-function-output-removed')
    expect(html).toContain(NOTE)
    expect(html).toContain('data-function-pane="request"')
    expect(html).not.toContain('data-function-pane="response"')
    expect(html).not.toContain('original_bytes')
    expect(html).toContain('exit 0')
  })

  // Prevents: a worker's view drawing an empty terminal, or throwing, on
  // details that are not its function's.
  it('reaches no renderer, and its row keeps the renderer’s title', () => {
    const drawn = vi.fn(() => <div>terminal</div>)
    const previewed = vi.fn(() => <div>preview</div>)
    const summarised = vi.fn((message: FunctionCallMessage) => ({
      title: (message.input as { command: string }).command,
    }))
    register({
      metadata: { display: true },
      tryRender: drawn,
      tryRenderPreview: previewed,
      tryRenderDisplay: drawn,
      rowSummary: summarised,
    })
    const html = renderToStaticMarkup(
      <FunctionCallCard message={call()} defaultOpen />,
    )
    expect(drawn).not.toHaveBeenCalled()
    expect(previewed).not.toHaveBeenCalled()
    expect(html).toContain(NOTE)
    expect(html).toContain('make')
    expect(summarised.mock.calls[0]?.[0].output).toEqual({
      content: [],
      details: null,
    })

    renderToStaticMarkup(
      <FunctionCallCard
        message={call({ output: { content: [], details: { exit_code: 0 } } })}
        defaultOpen
      />,
    )
    expect(drawn).toHaveBeenCalled()
    expect(previewed).toHaveBeenCalled()
  })

  it('is exported as its note', () => {
    expect(messagesToMarkdown([call()])).toContain(NOTE)
  })
})
