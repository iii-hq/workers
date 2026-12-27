// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Composer } from './Composer'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
const roots: Root[] = []
afterEach(async () => {
  for (const root of roots.splice(0)) await act(async () => root.unmount())
  document.body.replaceChildren()
})

async function mount(
  initialText = '',
  more: Partial<ComponentProps<typeof Composer>> = {},
) {
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  roots.push(root)
  const onSubmit = vi.fn()
  await act(async () =>
    root.render(
      <Composer
        model="test-model"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        initialText={initialText}
        showSuggestions
        externalInput={false}
        {...more}
      />,
    ),
  )
  return { container, onSubmit }
}

describe('composer starter prompts', () => {
  it('fills only its own editor and waits for the user to send', async () => {
    const first = await mount()
    const second = await mount()
    const starter = first.container.querySelector<HTMLButtonElement>(
      'button[data-starter][aria-label="Explain this project"]',
    )
    expect(starter).toBeDefined()
    const editor = first.container.querySelector('[contenteditable="true"]')
    await act(async () => starter?.click())
    expect(editor?.textContent).toContain("Explain this project's architecture")
    expect(
      second.container.querySelector('[contenteditable="true"]')?.textContent,
    ).toBe('')
    expect(first.onSubmit).not.toHaveBeenCalled()
    expect(second.onSubmit).not.toHaveBeenCalled()
    await act(async () =>
      first.container
        .querySelector<HTMLButtonElement>('[aria-label="send message"]')
        ?.click(),
    )
    expect(first.onSubmit).toHaveBeenCalledWith({
      text: "Explain this project's architecture and where I should start.",
      attachments: [],
    })
  })

  it('keeps an existing draft without offering replacement prompts', async () => {
    const { container } = await mount('Keep my unfinished request')
    // Still mounted (so the centred composer holds still) but faded and
    // out of reach: no clicks, no focus, nothing read out.
    const prompts = container.querySelector<HTMLElement>(
      '[aria-label="Suggested prompts"]',
    )
    expect(prompts?.hasAttribute('inert')).toBe(true)
    expect(prompts?.hasAttribute('data-dormant')).toBe(true)
    expect(
      container.querySelector('[contenteditable="true"]')?.textContent,
    ).toBe('Keep my unfinished request')
  })
})

const send = (container: HTMLElement) =>
  act(async () =>
    container
      .querySelector<HTMLButtonElement>('[aria-label="send message"]')
      ?.click(),
  )
/** What a key or a phone's keyboard does before the editor writes it. */
const write = (container: HTMLElement) =>
  act(async () => {
    container.querySelector('[contenteditable="true"]')?.dispatchEvent(
      new InputEvent('beforeinput', {
        inputType: 'insertText',
        bubbles: true,
      }),
    )
  })

it('tells what the person typed and sent from what a page put there or sent', async () => {
  const onSentByHand = vi.fn()
  const text = 'Sum up the open invoices'
  const typed = await mount(text, { onSentByHand })
  await write(typed.container)
  await send(typed.container)
  expect(onSentByHand.mock.calls).toEqual([
    [{ text, typed: true, withFiles: false }],
  ])

  // The page's words, sent by hand.
  const placed = await mount(text, { onSentByHand })
  await send(placed.container)
  expect(onSentByHand).toHaveBeenLastCalledWith({
    text,
    typed: false,
    withFiles: false,
  })

  // Written, taken out again, and then a starter prompt was picked.
  const picked = await mount('', { onSentByHand })
  await write(picked.container)
  await act(async () =>
    picked.container
      .querySelector<HTMLButtonElement>('button[data-starter]')
      ?.click(),
  )
  await send(picked.container)
  expect(onSentByHand).toHaveBeenCalledTimes(3)
  expect(onSentByHand.mock.lastCall?.[0].typed).toBe(false)

  // Sent by the page: not told at all.
  let asked: string | undefined = text
  const byPage = await mount(text, {
    onSentByHand,
    claimDraftSend: () => {
      const claimed = asked
      asked = undefined
      return claimed
    },
  })
  expect(byPage.onSubmit).toHaveBeenCalledTimes(1)
  expect(onSentByHand).toHaveBeenCalledTimes(3)
})
