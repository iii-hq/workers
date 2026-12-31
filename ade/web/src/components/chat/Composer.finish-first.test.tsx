// @vitest-environment jsdom
import { act, useContext } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { insertIntoComposer } from '@/lib/composer-insert'
import { type ComposerPlace, holdComposerPlace } from '@/lib/composer-place'
import { ComposerSendingContext } from '@/lib/composer-send'
import type { ComposerSending } from '@/types/injectable-ui'
import { Composer } from './Composer'

let root: Root | null = null
let sending: ComposerSending | undefined
function Mic() {
  sending = useContext(ComposerSendingContext)
  return null
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  if (root) await act(async () => root?.unmount())
  root = null
  sending = undefined
  document.body.innerHTML = ''
})

async function render(onSubmit: () => void, sessionId = 'one', key = 'same') {
  await act(async () =>
    root?.render(
      <Composer
        key={key}
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        initialText="Bring bread"
        sessionId={sessionId}
        externalInput
        composerActions={<Mic />}
      />,
    ),
  )
}

const wait = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
const press = (name: string) =>
  act(async () =>
    document.querySelector<HTMLElement>(`[aria-label="${name}"]`)?.click(),
  )

describe('a send while an action still has words for the draft', () => {
  it('waits for them and sends the draft with them, once', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    const finish = vi.fn(async () => {
      insertIntoComposer('and milk', { inline: true })
      return true
    })
    sending?.finishFirst(finish)
    await press('send message')
    await wait()
    expect(finish).toHaveBeenCalledOnce()
    expect(onSubmit).toHaveBeenCalledOnce()
    expect(onSubmit.mock.calls[0]?.[0].text).toBe('Bring bread and milk')
  })
  it('waits for them after Enter too', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    sending?.finishFirst(async () => {
      insertIntoComposer('and milk', { inline: true })
      return true
    })
    await act(async () =>
      document.querySelector('[contenteditable="true"]')?.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'Enter',
          code: 'Enter',
          keyCode: 13,
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    await wait()
    expect(onSubmit).toHaveBeenCalledOnce()
    expect(onSubmit.mock.calls[0]?.[0].text).toBe('Bring bread and milk')
  })
  it('sends words that went to the place marked for them', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    let place: ComposerPlace | null = null
    await act(async () => {
      place = holdComposerPlace(document.querySelector('[contenteditable]'))
    })
    const marked = place as ComposerPlace | null
    expect(marked?.sessionId).toBe('one')
    sending?.finishFirst(async () => marked?.insert(' and milk') ?? false)
    await press('send message')
    await wait()
    expect(onSubmit).toHaveBeenCalledOnce()
    expect(onSubmit.mock.calls[0]?.[0].text).toContain(' and milk')
    expect(onSubmit.mock.calls[0]?.[0].text.replace(' and milk', '')).toBe(
      'Bring bread',
    )
  })
  it('sends nothing twice, nor the draft alone, when Send is pressed again meanwhile', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    let done!: () => void
    sending?.finishFirst(
      () =>
        new Promise((resolve) => {
          done = () => {
            insertIntoComposer('and milk', { inline: true })
            resolve(true)
          }
        }),
    )
    await press('send message')
    await press('send message')
    expect(onSubmit).not.toHaveBeenCalled()
    await act(async () => done())
    await wait()
    expect(onSubmit).toHaveBeenCalledOnce()
    expect(onSubmit.mock.calls[0]?.[0].text).toBe('Bring bread and milk')
  })
  it('keeps the draft when they do not come', async () => {
    for (const finish of [
      async () => false,
      async () => Promise.reject(new Error('no words')),
    ]) {
      const onSubmit = vi.fn()
      await render(onSubmit)
      sending?.finishFirst(finish)
      await act(async () => sending?.send())
      await wait()
      expect(onSubmit).not.toHaveBeenCalled()
      // The next press is an ordinary one again.
    }
  })
  it('sends nothing of another chat that was opened meanwhile', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    let done!: (value: boolean) => void
    sending?.finishFirst(() => new Promise((resolve) => (done = resolve)))
    await press('send message')
    await render(onSubmit, 'two')
    await act(async () => done(true))
    await wait()
    expect(onSubmit).not.toHaveBeenCalled()
  })
  it('sends nothing once the composer has left, also when its chat is open again', async () => {
    // As the panel does it: a chat that is opened gets a composer of its own.
    for (const next of ['two', 'one']) {
      const onSubmit = vi.fn()
      await render(onSubmit)
      let done!: (value: boolean) => void
      sending?.finishFirst(() => new Promise((resolve) => (done = resolve)))
      await press('send message')
      await render(onSubmit, next, `${next} again`)
      await act(async () => done(true))
      await wait()
      expect(onSubmit).not.toHaveBeenCalled()
    }
  })
  it('sends at once when the action took its wish back', async () => {
    const onSubmit = vi.fn()
    await render(onSubmit)
    sending?.finishFirst(async () => false)()
    await press('send message')
    expect(onSubmit).toHaveBeenCalledOnce()
  })
})
