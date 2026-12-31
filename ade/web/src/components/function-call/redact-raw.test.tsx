/**
 * `redactRaw` — an injected renderer's declaration of what the card's RAW
 * exits may show (types/injectable-ui.ts).
 *
 * The card always mounts a `raw json` tab rendering `message.input` /
 * `message.output`, with a copy button beside each pane, so a renderer that
 * redacts a capability inside its own card has NOT contained it. Both exits
 * are pinned here: what the panes render (server-rendered HTML) and what the
 * copy button copies (`paneCopyText` — the single derivation `ValuePane`
 * hands `PaneShell`; ade/web has no DOM in unit tests, so the clipboard
 * is pinned at that seam rather than by clicking).
 *
 * `@/lib/ui-slots` is mocked because `useSyncExternalStore` would hand back
 * the (always empty) server snapshot under `renderToStaticMarkup`; the
 * fencing, `rawRedactor` and the panes below it are the real code. `Tabs` is
 * mocked to a passthrough because Radix renders only the ACTIVE tab — and
 * the leaking pane is the inactive one.
 */

import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { RegisteredRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { FunctionCallCard, paneCopyText } from './FunctionCallCard'
import {
  firstRendered,
  functionCallRenderers,
  RAW_REDACTION_FAILED,
  rawRedactor,
} from './renderer-registry'

const { injected } = vi.hoisted(() => ({
  injected: [] as RegisteredRenderer[],
}))

vi.mock('@/lib/ui-slots', () => ({
  useExtRenderers: () => injected,
}))

vi.mock('@/components/ui/Tabs', () => ({
  Tabs: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  TabsList: ({ children }: { children?: React.ReactNode }) => (
    <div>{children}</div>
  ),
  TabsTrigger: ({ children }: { children?: React.ReactNode }) => (
    <button type="button">{children}</button>
  ),
  TabsContent: ({ children }: { children?: React.ReactNode }) => (
    <div>{children}</div>
  ),
}))

const SECRET = 'rt-3f9a2c1e-7b64-4d0a-9c11-5e8ab2d4f077'
const MASKED = 'rt-3f9a…'
const FN = 'sandbox-code-runner::run'

/** A worker-shaped redactor: every string, object keys included. */
function maskDeep(value: unknown): unknown {
  if (typeof value === 'string') return value.replaceAll(SECRET, MASKED)
  if (value === null || typeof value !== 'object') return value
  if (Array.isArray(value)) return value.map(maskDeep)
  return Object.fromEntries(
    Object.entries(value as Record<string, unknown>).map(([k, v]) => [
      maskDeep(k),
      maskDeep(v),
    ]),
  )
}

function register(renderer: Partial<FunctionCallRenderer>) {
  injected.push({
    scope: 'sandbox-code-runner',
    path: 'sandbox-code-runner/page.js',
    renderer: {
      id: 'sandbox-code-runner/page.js#test',
      isMatch: (functionId) => functionId === FN,
      tryRender: () => null,
      ...renderer,
    },
  })
}

function message(
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage {
  return {
    id: 'm1',
    role: 'function-call',
    functionId: FN,
    createdAt: 0,
    input: { runtime_id: SECRET, code: `// ran in ${SECRET}` },
    output: { registered: [`sandbox-code-runner::${SECRET}::foo`] },
    durationMs: 12,
    ...extra,
  }
}

function html(extra: Partial<FunctionCallMessage> = {}): string {
  return renderToStaticMarkup(
    <FunctionCallCard message={message(extra)} defaultOpen />,
  )
}

function collapsedHtml(extra: Partial<FunctionCallMessage> = {}): string {
  return renderToStaticMarkup(<FunctionCallCard message={message(extra)} />)
}

/**
 * What the card's two copy buttons would put on the clipboard: the same
 * resolution the card does (`rawRedactor` over the live dispatch list), then
 * the pane's own copy-text derivation.
 */
function copyTexts(extra: Partial<FunctionCallMessage> = {}): string[] {
  const m = message(extra)
  const redact = rawRedactor(functionCallRenderers(injected), m.functionId)
  return [m.input, m.output].map((v) => paneCopyText(redact ? redact(v) : v))
}

beforeEach(() => {
  injected.length = 0
})
afterEach(() => {
  vi.restoreAllMocks()
})

describe('compact activity presentation', () => {
  it('reads marker, title, status, then the disclosure chevron', () => {
    const out = collapsedHtml({ description: 'Updating project files' })

    expect(out).toContain('data-timeline-activity-kind="function"')
    expect(out).toContain('>ƒ</div>')
    expect(out).toContain('data-iii-icon="chevron-down"')
    expect(out).not.toContain('left-full')
    expect(out).toContain('activity-status-icon')
    expect(out).toContain('data-activity-status-layer="running"')
    expect(out).toContain('data-activity-status-layer="done"')
    const marker = out.indexOf('data-timeline-activity-kind="function"')
    const title = out.indexOf('chat-tool-row__title')
    const status = out.indexOf('activity-status-icon')
    const chevron = out.indexOf('data-iii-icon="chevron-down"')
    expect(marker).toBeLessThan(title)
    expect(title).toBeLessThan(status)
    expect(status).toBeLessThan(chevron)
  })

  it('shows the settled facts at the trailing edge of the row', () => {
    const out = collapsedHtml({ description: 'Updating project files' })
    expect(out).toContain('chat-tool-row__title')
    expect(out).toContain('Updating project files')
    expect(out).toContain('chat-tool-row__meta')
    expect(out).toContain('1 registered · 12ms')
  })

  it('shimmers the running description beside a loading indicator', () => {
    const out = collapsedHtml({
      description: 'Updating project files',
      running: true,
      output: undefined,
      durationMs: undefined,
    })

    expect(out).toContain('function-call-shimmer')
    expect(out).toContain('animate-spin')
    expect(out).toContain('data-function-status="running"')
    expect(out).not.toContain('chat-tool-row__meta')
    expect(out).not.toContain('calling ')
  })

  it('shows an incrementally resolved function id without the generic fallback', () => {
    const out = collapsedHtml({
      functionId: 'state::se',
      input: { _streaming: '{"function":"state::se' },
      running: true,
      unresolvedTarget: false,
      output: undefined,
      durationMs: undefined,
    })

    expect(out).toContain('state::se')
    expect(out).not.toContain('calling ')
  })
})

describe('a renderer that declares redactRaw', () => {
  beforeEach(() => {
    register({ redactRaw: maskDeep })
  })

  it('redacts both panes of the default (no custom terminal) card', () => {
    const out = html()
    expect(out).not.toContain(SECRET)
    expect(out).toContain(MASKED)
  })

  it('redacts both panes of the raw json tab behind a custom terminal', () => {
    injected.length = 0
    // A card that renders none of the payload: the raw tab is exactly the
    // exposure this test exists for.
    register({
      redactRaw: maskDeep,
      tryRender: () => <span>custom terminal</span>,
    })
    const out = html()
    expect(out).toContain('custom terminal')
    expect(out).toContain('Show raw')
    expect(out).not.toContain(SECRET)
    expect(out).toContain(MASKED)
  })

  it('redacts the in-flight response pane and the streaming args tail', () => {
    expect(html({ running: true })).not.toContain(SECRET)
    const streaming = html({
      running: true,
      output: undefined,
      input: { _streaming: `{"runtime_id":"${SECRET}"` },
    })
    expect(streaming).not.toContain(SECRET)
    expect(streaming).toContain(MASKED)
  })

  it('redacts the pending-approval request pane', () => {
    const out = html({
      pendingApproval: true,
      output: undefined,
      durationMs: undefined,
    })
    expect(out).not.toContain(SECRET)
    expect(out).toContain(MASKED)
  })

  it('keeps the raw view of a waiting call out of the page until it is opened', () => {
    injected.length = 0
    register({
      redactRaw: maskDeep,
      tryRenderPreview: () => <span>worker preview</span>,
    })
    const out = html({
      pendingApproval: true,
      output: undefined,
      durationMs: undefined,
    })
    expect(out).toContain('worker preview')
    expect(out).toContain('Show raw')
    expect(out).not.toContain(SECRET)
  })

  it('redacts what the copy buttons copy', () => {
    const copied = copyTexts()
    expect(copied).toHaveLength(2)
    for (const text of copied) {
      expect(text).not.toContain(SECRET)
      expect(text).toContain(MASKED)
    }
  })

  it('redacts the copy of a result envelope, whose copy text is the whole value', () => {
    const [, response] = copyTexts({
      output: {
        content: [{ type: 'text', text: `ran in ${SECRET}` }],
        details: { runtime_id: SECRET },
      },
    })
    expect(response).not.toContain(SECRET)
    expect(response).toContain(MASKED)
  })
})

describe('without a matching redactRaw', () => {
  // These are the positive controls: they prove the payload's secret reaches
  // the HTML (and the clipboard) verbatim through the very same code path,
  // so the `not.toContain` assertions above are not vacuous.
  it('leaves the raw panes untouched when the renderer declares none', () => {
    register({})
    expect(html()).toContain(SECRET)
    expect(copyTexts()[0]).toContain(SECRET)
  })

  it('leaves a message the renderer does not claim untouched', () => {
    register({ redactRaw: maskDeep })
    expect(html({ functionId: 'shell::run' })).toContain(SECRET)
  })

  it('is untouched when nothing is injected at all', () => {
    expect(html()).toContain(SECRET)
  })
})

describe('a throwing redactRaw', () => {
  beforeEach(() => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    register({
      redactRaw: () => {
        throw new Error('boom')
      },
    })
  })

  it('fails closed: the placeholder renders, never the raw value', () => {
    const out = html()
    expect(out).not.toContain(SECRET)
    expect(out).toContain('redaction failed')
  })

  it('fails closed on the copy path too', () => {
    for (const text of copyTexts()) {
      expect(text).not.toContain(SECRET)
      expect(text).toBe(RAW_REDACTION_FAILED)
    }
  })
})

describe('rawRedactor', () => {
  it('runs every renderer that both claims the id and declares redactRaw', () => {
    const renderers: FunctionCallRenderer[] = [
      { id: 'a', isMatch: () => true, tryRender: () => null },
      {
        id: 'b',
        isMatch: (f) => f === FN,
        tryRender: () => null,
        redactRaw: (value) => `${value} b`,
      },
      {
        id: 'c',
        isMatch: () => true,
        tryRender: () => null,
        redactRaw: (value) => `${value} c`,
      },
    ]
    expect(rawRedactor(renderers, FN)?.('a')).toBe('a b c')
    expect(rawRedactor(renderers, 'other::fn')?.('a')).toBe('a c')
    expect(rawRedactor(renderers.slice(0, 1), FN)).toBeUndefined()
  })

  it('what one worker hides stays hidden behind another that hides nothing', () => {
    register({ redactRaw: (value) => value })
    register({ redactRaw: maskDeep })
    expect(html()).not.toContain(SECRET)
    for (const text of copyTexts()) expect(text).not.toContain(SECRET)
  })

  it('stays withheld once one of them fails, whoever comes after', () => {
    const later = vi.fn((value: unknown) => value)
    register({
      redactRaw: () => {
        throw new Error('no')
      },
    })
    register({ redactRaw: later })
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const redact = rawRedactor(functionCallRenderers(injected), FN)
    expect(redact?.({ key: SECRET })).toBe(RAW_REDACTION_FAILED)
    expect(later).not.toHaveBeenCalled()
  })
})

describe('injected renderer dispatch', () => {
  it('does not call render methods when isMatch rejects the function id', () => {
    const tryRender = vi.fn(() => <span>wrong settled renderer</span>)
    const tryRenderRunning = vi.fn(() => <span>wrong running renderer</span>)
    const tryRenderPreview = vi.fn(() => <span>wrong preview renderer</span>)
    const tryRenderDisplay = vi.fn(() => <span>wrong display renderer</span>)
    register({
      isMatch: () => false,
      tryRender,
      tryRenderRunning,
      tryRenderPreview,
      tryRenderDisplay,
    })
    const [renderer] = functionCallRenderers(injected)
    const m = message({ functionId: 'coder::tree' })

    expect(renderer.tryRender(m)).toBeNull()
    expect(renderer.tryRenderRunning?.(m)).toBeNull()
    expect(renderer.tryRenderPreview?.(m)).toBeNull()
    expect(renderer.tryRenderDisplay?.(m)).toBeNull()
    expect(tryRender).not.toHaveBeenCalled()
    expect(tryRenderRunning).not.toHaveBeenCalled()
    expect(tryRenderPreview).not.toHaveBeenCalled()
    expect(tryRenderDisplay).not.toHaveBeenCalled()
  })

  it('falls through a non-matching renderer to the matching owner', () => {
    const wrong = vi.fn(() => <span>wrong renderer</span>)
    const right = vi.fn(() => <span>right renderer</span>)
    register({
      id: 'shell/page.js#agent-run',
      isMatch: () => false,
      tryRender: wrong,
      metadata: { display: true },
    })
    register({
      id: 'worker/page.js#coder',
      isMatch: (functionId) => functionId === 'coder::tree',
      tryRender: right,
    })
    const m = message({ functionId: 'coder::tree' })
    const rendered = firstRendered(functionCallRenderers(injected), (r) =>
      r.tryRender(m),
    )

    expect(rendered?.renderer.id).toBe('worker/page.js#coder')
    expect(wrong).not.toHaveBeenCalled()
    expect(right).toHaveBeenCalledOnce()
  })

  it('keeps the first-party function view when an earlier display renderer does not match', () => {
    const NullView = () => null
    const accidental = vi.fn(() => <NullView />)
    register({
      id: 'shell/page.js#agent-run',
      isMatch: () => false,
      tryRender: accidental,
      metadata: { display: true },
    })

    const out = html({
      functionId: 'coder::tree',
      input: { path: '.' },
      output: {
        path: '/workspace/project',
        root: {
          name: 'project',
          kind: 'dir',
          size: 0,
          mtime: 1_760_000_000,
          children: [
            {
              name: 'README.md',
              kind: 'file',
              size: 128,
              mtime: 1_760_000_000,
            },
          ],
        },
      },
    })

    expect(accidental).not.toHaveBeenCalled()
    expect(out).toContain('/workspace/project')
    expect(out).toContain('README.md')
  })
})

describe('agent activity and prominent injected content', () => {
  it('uses the short description as the collapsed activity label', () => {
    const out = collapsedHtml({ description: 'Updating project files' })
    expect(out).toContain('Updating project files')
    expect(out).not.toContain('called ')
    expect(out).toContain('data-expanded="false"')
    expect(out).not.toContain('chat-tool-row__body')
  })

  it('opens the payload under the row when the activity is expanded', () => {
    const out = html({ description: 'Updating project files' })
    expect(out).toContain('data-expanded="true"')
    expect(out).toContain('chat-tool-row__body')
  })

  it('reveals the concrete function identity inside the expanded details', () => {
    const out = html({ description: 'Updating project files' })
    expect(out).toContain('copy function id')
    expect(out).toContain('sandbox-code-runner::')
  })

  it('shows display-marked renderer content while details stay collapsed', () => {
    register({
      metadata: { display: true },
      tryRender: () => <div>worker-owned artifact</div>,
    })
    const out = collapsedHtml({ description: 'Updating project files' })
    expect(out).toContain('worker-owned artifact')
    expect(out).not.toContain('raw json')
  })

  it('keeps a display-marked renderer in the same host slot while it settles', () => {
    register({
      metadata: { display: true },
      tryRenderRunning: () => <div>worker artifact · running</div>,
      tryRender: () => <div>worker artifact · settled</div>,
    })

    const running = collapsedHtml({
      running: true,
      output: undefined,
      durationMs: undefined,
    })
    const settled = collapsedHtml()

    expect(running).toContain('data-function-display-slot=""')
    expect(running).toContain('data-state="running"')
    expect(running).toContain('worker artifact · running')
    expect(running.match(/data-function-display-slot/g)).toHaveLength(1)

    expect(settled).toContain('data-function-display-slot=""')
    expect(settled).toContain('data-state="done"')
    expect(settled).toContain('worker artifact · settled')
    expect(settled.match(/data-function-display-slot/g)).toHaveLength(1)
  })

  it('keeps the display surface mounted while its details expand underneath', () => {
    register({
      metadata: { display: true, displayAction: 'expand' },
      tryRender: () => <div>full observer details</div>,
      tryRenderDisplay: () => <div>observer added summary</div>,
    })

    const closed = collapsedHtml({ description: 'Observing a function' })
    expect(closed).toContain('observer added summary')
    expect(closed).toContain('full observer details')
    expect(closed).toContain('Show details for sandbox-code-runner::run')
    expect(closed).toContain('aria-expanded="false"')
    expect(closed).toContain('aria-hidden="true"')
    expect(closed).not.toContain('fcall-chrome')

    const expanded = html({ description: 'Observing a function' })
    expect(expanded).toContain('full observer details')
    expect(expanded).toContain('observer added summary')
    expect(expanded).toContain('Hide details for sandbox-code-runner::run')
    expect(expanded).toContain('aria-expanded="true"')
    expect(expanded).not.toContain('fcall-chrome')
  })

  it('keeps expandable renderer details in place when the receipt replaces its running header', () => {
    register({
      metadata: { display: true, displayAction: 'expand' },
      tryRenderRunning: () => <div>persistent observer details</div>,
      tryRender: () => <div>persistent observer details</div>,
      tryRenderDisplay: (current) =>
        current.running ? null : <div>observer receipt</div>,
    })

    const running = collapsedHtml({
      running: true,
      output: undefined,
      durationMs: undefined,
    })
    const settled = collapsedHtml()

    expect(running).toContain('data-function-renderer-details-slot=""')
    expect(running).toContain('persistent observer details')
    expect(running).toContain('aria-expanded="true"')
    expect(running).not.toContain('observer receipt')

    expect(settled).toContain('data-function-renderer-details-slot=""')
    expect(settled).toContain('persistent observer details')
    expect(settled).toContain('observer receipt')
    expect(settled).toContain('aria-expanded="false"')
  })

  it('hides an unmarked renderer when collapsed but uses it when expanded', () => {
    register({ tryRender: () => <div>compact terminal</div> })
    const message = { description: 'Running a compact action' }

    expect(collapsedHtml(message)).not.toContain('compact terminal')
    expect(html(message)).toContain('compact terminal')
  })
})

describe('an error output no renderer draws', () => {
  const failed = {
    functionId: 'workflow::start',
    input: { runtime_id: SECRET },
    output: {
      error: { kind: 'function_error', message: `rejected ${SECRET}` },
    },
  }

  it('renders the error panel above the footer with a raw toggle', () => {
    const out = html(failed)
    expect(out).toContain('data-error-card=""')
    expect(out).toContain('Call failed')
    expect(out).toContain('Invocation error')
    expect(out).toContain('Show raw')
    expect(out.indexOf('data-error-card')).toBeLessThan(
      out.indexOf('data-function-call-footer'),
    )
  })

  it('also draws it when the claiming renderer returns null', () => {
    register({ isMatch: (f) => f === 'workflow::start' })
    expect(html(failed)).toContain('data-error-card=""')
  })

  it('leaves a success output on the JSON fallback', () => {
    const out = html({ functionId: 'workflow::start' })
    expect(out).not.toContain('data-error-card')
    expect(out).not.toContain('Show raw')
    expect(out).toContain('data-function-call-footer')
  })

  it('leaves denial-shaped success data on the JSON fallback', () => {
    for (const output of [
      { status: 'denied', reason: 'stored value' },
      { content: [], details: { status: 'denied', denied_by: 'user' } },
    ]) {
      const out = html({ functionId: 'workflow::start', output })
      expect(out).not.toContain('data-error-card')
      expect(out).toContain('data-function-call-footer')
    }
  })

  it('lets an injected renderer that draws the error win', () => {
    register({
      isMatch: (f) => f === 'workflow::start',
      tryRender: () => <span>worker error view</span>,
    })
    const out = html(failed)
    expect(out).toContain('worker error view')
    expect(out).not.toContain('data-error-card')
  })

  it('shows the panel through the claiming renderer redactRaw', () => {
    register({ isMatch: (f) => f === 'workflow::start', redactRaw: maskDeep })
    const out = html(failed)
    expect(out).toContain('data-error-card=""')
    expect(out).not.toContain(SECRET)
    expect(out).toContain(MASKED)
  })

  it('leaves redaction of other functions unchanged', () => {
    register({ redactRaw: maskDeep })
    expect(rawRedactor(functionCallRenderers(injected), FN)).toBeDefined()
    expect(
      rawRedactor(functionCallRenderers(injected), 'workflow::start'),
    ).toBeUndefined()
    expect(html(failed)).toContain(SECRET)
  })
})
