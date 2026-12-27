// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ModelOption, ThinkingLevel } from '@/types/chat'
import { Composer } from './Composer'
import { CYCLE_EFFORT_BINDING, effortStep } from './speed'

const OPUS = 'claude-code::claude-code/claude-opus-5-5'
const SONNET = 'claude-code::claude-code/claude-sonnet-5-5'
const OPTIONS: ModelOption[] = [
  {
    id: OPUS,
    label: 'claude opus 5.5',
    speeds: [{ speed: 'fast' }],
    supportsThinking: true,
    reasoningEfforts: [
      { effort: 'low' },
      { effort: 'medium' },
      { effort: 'high' },
    ],
  },
  { id: SONNET, label: 'claude sonnet 5.5' },
]

let roots: Root[] = []

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // A Mac, so Mod is ⌘ and the chord is the real ⌘⇧E.
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(
    'Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) AppleWebKit/537.36',
  )
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
})

afterEach(async () => {
  for (const root of roots) await act(async () => root.unmount())
  roots = []
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

/** A workspace pane holding a transcript area and a composer. */
async function pane(
  id: string,
  model: string,
  onSpeedChange = vi.fn(),
  modelLockedReason?: string,
  thinkingLevel: ThinkingLevel = 'default',
) {
  const onThinkingLevelChange = vi.fn()
  const section = document.createElement('section')
  section.dataset.workspacePaneId = id
  section.tabIndex = -1
  const transcript = document.createElement('div')
  transcript.tabIndex = -1
  const mount = document.createElement('div')
  section.append(transcript, mount)
  document.body.append(section)
  const root = createRoot(mount)
  roots.push(root)
  await act(async () =>
    root.render(
      <Composer
        model={model}
        modelOptions={OPTIONS}
        permissionMode="manual"
        thinkingLevel={thinkingLevel}
        speed="standard"
        onSpeedChange={onSpeedChange}
        onModelChange={vi.fn()}
        onThinkingLevelChange={onThinkingLevelChange}
        modelLockedReason={modelLockedReason}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
      />,
    ),
  )
  return { section, transcript, onSpeedChange, onThinkingLevelChange }
}

function chord(target: Element, key = 'E', code = 'KeyE') {
  const event = new KeyboardEvent('keydown', {
    key,
    code,
    metaKey: true,
    shiftKey: true,
    bubbles: true,
    cancelable: true,
  })
  target.dispatchEvent(event)
  return event
}

describe('⌘⇧E toggles Fast', () => {
  it('works from anywhere in the chat pane, not only the editor', async () => {
    const { transcript, onSpeedChange } = await pane('p1', OPUS)
    const event = chord(transcript)
    expect(onSpeedChange).toHaveBeenCalledWith('fast')
    expect(event.defaultPrevented).toBe(true)
  })

  it('answers only for its own pane in a split', async () => {
    const left = await pane('left', OPUS)
    const right = await pane('right', OPUS)
    chord(right.transcript)
    expect(right.onSpeedChange).toHaveBeenCalledOnce()
    expect(left.onSpeedChange).not.toHaveBeenCalled()
  })

  it('leaves the key alone on a model without Fast', async () => {
    const { transcript, onSpeedChange } = await pane('p1', SONNET)
    const event = chord(transcript)
    expect(onSpeedChange).not.toHaveBeenCalled()
    expect(event.defaultPrevented).toBe(false)
  })

  it('leaves speed and effort to the agent profile that sets the model', async () => {
    expect(CYCLE_EFFORT_BINDING).toBe('Mod+Shift+/')
    const free = await pane('free', OPUS)
    chord(free.transcript, '?', 'Slash')
    expect(free.onThinkingLevelChange).toHaveBeenCalledOnce()
    const locked = await pane('locked', OPUS, vi.fn(), 'A profile sets it.')
    chord(locked.transcript, '?', 'Slash')
    chord(locked.transcript)
    expect(locked.onThinkingLevelChange).not.toHaveBeenCalled()
    expect(locked.onSpeedChange).not.toHaveBeenCalled()
  })

  it('ignores the chord outside any pane', async () => {
    const { onSpeedChange } = await pane('p1', OPUS)
    const outside = document.body.appendChild(document.createElement('div'))
    chord(outside)
    expect(onSpeedChange).not.toHaveBeenCalled()
  })
})

describe('⌃⇧. and ⌃⇧, step the effort', () => {
  function step(target: Element, up: boolean, more: KeyboardEventInit = {}) {
    const event = new KeyboardEvent('keydown', {
      key: up ? '>' : '<',
      code: up ? 'Period' : 'Comma',
      ctrlKey: true,
      shiftKey: true,
      bubbles: true,
      cancelable: true,
      ...more,
    })
    target.dispatchEvent(event)
    return event
  }
  const at = (level: ThinkingLevel, locked?: string) =>
    pane(`p-${level}`, OPUS, vi.fn(), locked, level)

  it('goes one level up and one down', async () => {
    const { transcript, onThinkingLevelChange } = await at('medium')
    expect(step(transcript, true).defaultPrevented).toBe(true)
    expect(onThinkingLevelChange).toHaveBeenLastCalledWith('high')
    expect(step(transcript, false).defaultPrevented).toBe(true)
    expect(onThinkingLevelChange).toHaveBeenLastCalledWith('low')
  })

  it('goes round at the ends, and a held key is one step', async () => {
    const { transcript, onThinkingLevelChange } = await at('high')
    step(transcript, true)
    expect(onThinkingLevelChange).toHaveBeenLastCalledWith('low')
    expect(step(transcript, true, { repeat: true }).defaultPrevented).toBe(true)
    expect(onThinkingLevelChange).toHaveBeenCalledOnce()
  })

  it('leaves the keys to another field in the pane', async () => {
    const { section, onThinkingLevelChange } = await at('medium')
    const field = section.appendChild(document.createElement('textarea'))
    expect(step(field, true).defaultPrevented).toBe(false)
    // French AZERTY types the slash of ⌃⇧/ there.
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Linux x86_64')
    const slash = step(field, true, { key: '/' })
    expect(slash.defaultPrevented).toBe(false)
    expect(onThinkingLevelChange).not.toHaveBeenCalled()
  })

  it('leaves the effort alone where a profile sets the model', async () => {
    const locked = await at('medium', 'A profile sets it.')
    step(locked.transcript, true)
    expect(locked.onThinkingLevelChange).not.toHaveBeenCalled()
  })

  it.each([
    ['US comma', 'Comma', '<', -1],
    ['US period', 'Period', '>', 1],
    ['AZERTY, where Shift+Comma types a dot', 'Comma', '.', -1],
    ['AZERTY, where Shift+Period types a slash', 'Period', '/', 1],
    ['Dvorak <', 'KeyW', '<', -1],
    ['Dvorak >', 'KeyE', '>', 1],
    ['the key beside a German Shift', 'IntlBackslash', '>', null],
    ['Dvorak V, where US has the period', 'Period', 'V', null],
    ['Russian, on the same two keys', 'Comma', 'Б', -1],
    ['another key', 'KeyE', 'E', null],
  ])('%s', (_, code, key, expected) => {
    const event = { code, key, ctrlKey: true, shiftKey: true }
    const none = { altKey: false, metaKey: false }
    expect(effortStep({ ...event, ...none })).toBe(expected)
    expect(effortStep({ ...event, ...none, metaKey: true })).toBeNull()
    expect(effortStep({ ...event, ...none, shiftKey: false })).toBeNull()
  })
})
