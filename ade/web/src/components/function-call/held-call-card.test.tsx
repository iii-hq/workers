// @vitest-environment jsdom
/**
 * The card of a call that waits for approval: it names the function, shows
 * the request that is sent, or keeps it one click away, and says what
 * "approve always" allows.
 */
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { RegisteredRenderer } from '@/lib/ui-slots'
import type { FunctionCallMessage } from '@/types/chat'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { FunctionCallCard, paneCopyText } from './FunctionCallCard'

const { injected } = vi.hoisted(() => ({
  injected: [] as RegisteredRenderer[],
}))
vi.mock('@/lib/ui-slots', () => ({ useExtRenderers: () => injected }))

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  injected.length = 0
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function show(
  extra: Partial<FunctionCallMessage>,
  onAlwaysAllow?: () => void,
) {
  const message: FunctionCallMessage = {
    id: 'm1',
    role: 'function-call',
    functionId: 'notes::update',
    input: { path: 'a', all: true },
    pendingApproval: true,
    createdAt: 0,
    ...extra,
  }
  await act(async () =>
    root.render(
      <TooltipProvider>
        <FunctionCallCard
          key={Math.random()}
          message={message}
          onAlwaysAllow={onAlwaysAllow}
        />
      </TooltipProvider>,
    ),
  )
}

function preview(
  functionId: string,
  tryRenderPreview: FunctionCallRenderer['tryRenderPreview'],
) {
  injected.push({
    scope: 'worker',
    path: 'worker/page.js',
    renderer: {
      id: 'worker/page.js#test',
      isMatch: (id) => id === functionId,
      tryRender: () => null,
      tryRenderPreview,
    },
  })
}

const click = (action: string) =>
  act(async () =>
    host
      .querySelector<HTMLElement>(`[data-message-action="${action}"]`)
      ?.click(),
  )
/** The text of the panes on screen: one behind "Show raw" is not. */
const panes = (label: string) =>
  [...host.querySelectorAll(`[data-function-pane="${label}"]`)]
    .filter((pane) => !pane.closest('[inert]'))
    .map((pane) => pane.textContent ?? '')
const title = () => host.querySelector('.chat-tool-row__title')?.textContent
const named = () => host.querySelector('.chat-tool-row__fn')?.textContent
const rawToggle = () =>
  host.querySelector('[data-message-action="toggle-raw"]')?.textContent

describe('a waiting call', () => {
  it('uses only the request for a waiting call, even with a brief', async () => {
    const input = { command: 'make check' }
    const seen = vi.fn(() => null)
    preview('shell::exec', seen)
    await show({
      functionId: 'shell::exec',
      input,
      unloaded: true,
      brief: { bytes: 9000, content: [], details: { exit_code: 0 } },
    })
    expect(seen).toHaveBeenCalledWith(
      expect.objectContaining({ input, brief: undefined }),
    )
    expect(named()).toBe('ƒ shell::exec')
    expect(panes('request').join()).toContain('make check')
    expect(panes('response')).toEqual([])
    expect(host.textContent).not.toContain('exit 0')
  })

  it('names its function, open or collapsed', async () => {
    await show({ description: 'Update note a' })
    expect(title()).toBe('Agent says: Update note a')
    expect(named()).toBe('ƒ notes::update')
    expect(panes('request').join()).toContain('"all": true')
    expect(panes('response')).toEqual([])
    // The request is on screen: there is nothing more to open.
    expect(rawToggle()).toBeUndefined()

    await click('toggle')
    expect(named()).toBe('ƒ notes::update')
    expect(panes('request')).toEqual([])
    expect(rawToggle()).toBe('Show raw')
    await click('toggle-raw')
    expect(panes('request').join()).toContain('"all": true')
    expect(panes('response')).toEqual([])
  })

  it("writes the function id out, whatever a worker's label shortens", async () => {
    injected.push({
      scope: 'worker',
      path: 'worker/page.js',
      renderer: {
        id: 'worker/page.js#label',
        isMatch: () => true,
        tryRender: () => null,
        FunctionIdLabel: () => <span>delete</span>,
      },
    })
    await show({})
    expect(named()).toBe('ƒ notes::update')
  })

  it("marks only the agent's words as such", async () => {
    await show({})
    expect(title()).toBe('notes::update')
    const observe = {
      functionId: 'harness::observe',
      description: 'Registering an observer for the build',
    }
    await show({ ...observe, input: {} })
    expect(title()).toBe('Agent says: Observing the build')
    await show({ ...observe, input: { function_id: 'state::on-changed' } })
    expect(title()).toBe('Observing state::on-changed')
    await show({ ...observe, input: {}, description: undefined })
    expect(title()).toBe('Observing a function')
  })

  it('leaves a settled call as it was', async () => {
    await show({
      description: 'Update note a',
      pendingApproval: false,
      output: { ok: true },
    })
    expect(title()).toBe('Update note a')
    expect(named()).toBeUndefined()
    await click('toggle')
    expect(host.querySelectorAll('.chat-tool-row__fn')).toHaveLength(1)
    expect(panes('request')).toHaveLength(1)
    expect(panes('response')).toHaveLength(1)
    expect(rawToggle()).toBeUndefined()
  })
})

describe('a preview that draws nothing gives way to the request', () => {
  it('when it cannot read the request', async () => {
    await show({
      functionId: 'web::fetch',
      input: { path: 'a', all: true },
    })
    expect(panes('request').join()).toContain('"path": "a"')
  })

  it('when its component draws nothing, or crashes', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const Empty = () => null
    const Crash = () => {
      throw new Error('no such field')
    }
    for (const Preview of [Empty, Crash]) {
      injected.length = 0
      preview('notes::update', () => <Preview />)
      await show({})
      expect(panes('request').join()).toContain('"all": true')
    }
  })

  it('and stays when it draws the call, with the request behind Show raw', async () => {
    await show({
      functionId: 'web::fetch',
      input: {
        url: 'https://example.com',
        method: 'POST',
        headers: { 'x-team': 'blue' },
        body: 'hello',
      },
    })
    expect(host.textContent).toContain('https://example.com')
    expect(panes('request')).toEqual([])
    await click('toggle-raw')
    expect(panes('request').join()).toContain('"x-team": "blue"')
    expect(panes('request').join()).toContain('hello')
  })
})

describe('a request with a content list', () => {
  it('is shown as it is sent, without a preview', async () => {
    preview('notes::update', () => <span>a preview</span>)
    const text = { type: 'text', text: 'hi' }
    for (const extra of [
      { content: [], details: { path: 'b' } },
      { content: [text], details: { path: 'b' } },
      { content: [text] },
    ]) {
      await show({ input: { path: 'a', ...extra } })
      expect(host.textContent).not.toContain('a preview')
      expect(panes('request').join()).toContain('"path": "a"')
    }
    await show({ input: { path: 'a' } })
    expect(host.textContent).toContain('a preview')
  })

  it("has none of the worker's words on its row either", async () => {
    injected.push({
      scope: 'worker',
      path: 'worker/page.js',
      renderer: {
        id: 'worker/page.js#words',
        isMatch: () => true,
        tryRender: () => null,
        rowSummary: () => ({ title: 'Update a' }),
      },
    })
    await show({})
    expect(title()).toBe('Update a')
    await show({ input: { path: 'a', content: [], details: { path: 'b' } } })
    expect(title()).toBe('notes::update')
  })

  it('is shown whole when it has nothing else', async () => {
    await show({
      input: { content: [{ type: 'text', text: 'hi' }], details: { n: 1 } },
    })
    expect(panes('request').join()).toContain('"content": [')
    expect(panes('request').join()).toContain('"details": {')
  })
})

describe('a request with values its worker hides', () => {
  const HIDDEN = '[hidden by notes]'
  const hides: FunctionCallRenderer = {
    id: 'worker/page.js#hides',
    isMatch: () => true,
    tryRender: () => null,
    redactRaw: (value) =>
      value && typeof value === 'object' && 'body' in value
        ? { ...value, body: HIDDEN }
        : value,
  }
  const input = { path: 'a', body: { text: 'all of it' } }
  const shown = () => panes('request').join()

  it('says so, and shows them behind Show raw', async () => {
    for (const tryRenderPreview of [undefined, () => <span>a preview</span>]) {
      injected.length = 0
      injected.push({
        scope: 'worker',
        path: 'worker/page.js',
        renderer: { ...hides, tryRenderPreview },
      })
      await show({ input })
      // Not in the page at all until a person asks for them.
      expect(host.innerHTML).not.toContain('all of it')
      if (!tryRenderPreview) {
        expect(shown()).toContain(HIDDEN)
        expect(shown()).toContain('some values hidden by the worker')
      }
      expect(rawToggle()).toBe('Show raw with hidden values')
      await click('toggle-raw')
      expect(shown()).toContain('all of it')
      await click('toggle-raw')
      expect(host.innerHTML).not.toContain('all of it')
    }
  })

  it('says that they are in what the agent wrote', async () => {
    injected.push({ scope: 'worker', path: 'worker/page.js', renderer: hides })
    await show({ input, inputExcerpt: true, writtenInput: input })
    expect(shown()).toContain('some values hidden by the worker')
    expect(shown()).toContain('long values may be cut')
    expect(host.innerHTML).not.toContain('all of it')
    const toggle = host.querySelector('[data-message-action="toggle-written"]')
    expect(toggle?.textContent).toBe(
      'Show what the agent wrote with hidden values',
    )
  })

  it('stays hidden once it settled, and is not mentioned when nothing is', async () => {
    injected.push({
      scope: 'worker',
      path: 'worker/page.js',
      renderer: { ...hides, tryRender: () => <span>a view</span> },
    })
    await show({ input: { path: 'a' } })
    expect(rawToggle()).toBeUndefined()
    expect(shown()).not.toContain('hidden')
    await show({ input, pendingApproval: false, output: {} })
    await click('toggle')
    expect(rawToggle()).toBe('Show raw')
    await click('toggle-raw')
    expect(shown()).toContain(HIDDEN)
    expect(host.innerHTML).not.toContain('all of it')
  })
})

describe('the request of a waiting call', () => {
  it('says when it is the excerpt of the gate', async () => {
    const hint = 'long values may be cut, secrets masked'
    await show({})
    expect(panes('request').join()).not.toContain(hint)
    await show({ inputExcerpt: true })
    expect(panes('request').join()).toContain(hint)
    // Beside a preview too, which does not say it.
    preview('notes::update', () => <span>a preview</span>)
    await show({ inputExcerpt: true })
    expect(host.textContent).toContain('a preview')
    expect(panes('request').join()).toContain(hint)
    // And once it settled.
    injected.length = 0
    await show({ inputExcerpt: true, pendingApproval: false, output: {} })
    await click('toggle')
    expect(panes('request').join()).toContain(hint)
  })

  it('has what the agent wrote a click away, under that name', async () => {
    const own = 'what the agent wrote'
    const toggle = () =>
      host.querySelector('[data-message-action="toggle-written"]')?.textContent
    await show({ inputExcerpt: true })
    expect(toggle()).toBeUndefined()

    // A `content` list too: it is shown as it was written.
    const writtenInput = { path: 'b', content: [], details: { n: 1 } }
    const differs = { inputExcerpt: true, writtenInput }
    await show(differs)
    expect(panes('request').join()).toContain('"path": "a"')
    expect(panes(own)).toEqual([])
    expect(toggle()).toBe('Show what the agent wrote')
    await click('toggle-written')
    expect(panes('request')).toHaveLength(1)
    expect(panes(own)).toHaveLength(1)
    expect(panes(own).join()).toContain('"path": "b"')
    expect(panes(own).join()).toContain(
      'may differ from the request that will run',
    )
    await click('toggle-written')
    expect(panes(own)).toEqual([])

    // Once the call settled there is nothing left to decide.
    await show({ ...differs, pendingApproval: false, output: {} })
    await click('toggle')
    expect(toggle()).toBeUndefined()
  })

  it('has a JSON text as it is sent', async () => {
    const text = '{"n": 1, "n": 2}'
    const pane = (label: string) =>
      host.querySelector(`[data-function-pane="${label}"] pre`)?.textContent
    for (const input of [{ body: text }, text]) {
      await show({ input, inputExcerpt: true, writtenInput: input })
      expect(pane('request')).toBe(text)
      await click('toggle-written')
      expect(pane('what the agent wrote')).toBe(text)
      expect(paneCopyText(input, true)).toBe(text)
      // It is laid out once the call settled.
      await show({ input, pendingApproval: false, output: {} })
      await click('toggle')
      expect(pane('request')).toBe('{\n  "n": 2\n}')
    }
  })

  it('wraps its long lines, and folds a long one', async () => {
    await show({ input: { text: 'x'.repeat(3000), path: 'a' } })
    const pane = host.querySelector('[data-function-pane="request"]')
    expect(pane?.querySelector('pre')?.className).toContain(
      'whitespace-pre-wrap',
    )
    expect(pane?.textContent).toContain('Show all')
    await show({ input: { text: 'x'.repeat(300), path: 'a' } })
    expect(host.textContent).not.toContain('Show all')
  })
})

describe('approve always', () => {
  const actions = () =>
    host.querySelector('[data-approval-actions]')?.parentElement?.textContent

  it('names the function for every id', async () => {
    for (const functionId of [
      'coder::delete-file',
      'sandbox::exec',
      'state::list',
    ]) {
      await show({ functionId }, () => {})
      expect(actions()).toContain(
        `Approve always also allows every later call of ${functionId} in the chat that made it.`,
      )
    }
    await show({ functionId: 'state::list', namespace: 'laptop' }, () => {})
    expect(actions()).toContain(
      'every later call of state::list in namespace laptop in the chat that made it.',
    )
  })

  it('says nothing of it when it is not offered', async () => {
    await show({ functionId: 'state::list' })
    expect(actions()).not.toContain('Approve always')
  })
})

describe('a call held again on the same card', () => {
  type CardProps = Parameters<typeof FunctionCallCard>[0]
  /** The same card, not a new one. */
  const hold = (
    extra: Partial<FunctionCallMessage>,
    handlers: Partial<CardProps>,
  ) =>
    act(async () =>
      root.render(
        <TooltipProvider>
          <FunctionCallCard
            message={{
              id: 'm1',
              role: 'function-call',
              functionId: 'state::set',
              input: { path: 'a' },
              pendingApproval: true,
              createdAt: 0,
              ...extra,
            }}
            {...handlers}
          />
        </TooltipProvider>,
      ),
    )
  const press = (text: string) =>
    act(async () =>
      [...host.querySelectorAll('button')]
        .find((button) => button.textContent?.startsWith(text))
        ?.click(),
    )
  const approve = () =>
    host.querySelector<HTMLButtonElement>('[data-message-action="approve"]')

  it.each([
    ['approve always', {}],
    ['always allow', { filesystemAccess: { requestedRoot: '/data' } }],
  ])('closes the open confirmation of “%s”', async (label, extra) => {
    const handlers = { onAlwaysAllow() {}, onResolveFilesystemAccess() {} }
    const confirmation = () => document.querySelector('[role$="dialog"]')
    await hold({ ...extra, pendingAt: 1 }, handlers)
    await press(label)
    expect(confirmation()).not.toBeNull()
    await hold({ ...extra, pendingAt: 2 }, handlers)
    expect(confirmation()).toBeNull()
  })

  it('has live buttons, which a late answer to the hold before leaves alone', async () => {
    const failures: ((reason: Error) => void)[] = []
    const handlers = {
      onApprove: () =>
        new Promise<void>((_, reject) => void failures.push(reject)),
    }
    await hold({ pendingAt: 1 }, handlers)
    await press('approve')
    expect(approve()?.textContent).toBe('approving…')

    await hold({ pendingAt: 2 }, handlers)
    expect(approve()?.textContent).toBe('approve')
    expect(approve()?.disabled).toBe(false)

    await press('approve')
    await act(async () => failures[0](new Error('too late')))
    expect(approve()?.textContent).toBe('approving…')
    expect(host.textContent).not.toContain('too late')
    await act(async () => failures[1](new Error('not waiting')))
    expect(host.textContent).toContain('not waiting')
  })
})
