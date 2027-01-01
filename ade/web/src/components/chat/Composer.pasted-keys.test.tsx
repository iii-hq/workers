// @vitest-environment jsdom
import {
  $createParagraphNode,
  $getRoot,
  type LexicalEditor,
  REDO_COMMAND,
  UNDO_COMMAND,
} from 'lexical'
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { KEPT_MS, keptReference } from '@/lib/pasted-keys/store'
import {
  button,
  editor,
  everSaid,
  expectKept,
  mountPane,
  NPM,
  OTHER,
  onSubmit,
  paste,
  press,
  render,
  root,
  setupComposer,
  strip,
} from './pasted-keys/composer-fixture'

setupComposer()

describe('a key pasted into the draft', () => {
  it('becomes a chip, and is in neither the draft nor the page', async () => {
    await render()
    await paste(NPM)
    expect(strip()?.textContent).toContain('NPM_TOKEN')
    expect(editor().textContent).toBe('')
    expect(document.body.innerHTML).not.toContain(NPM)
    expect(everSaid()).not.toContain(NPM)
  })

  it('leaves the other lines in the draft', async () => {
    await render()
    await paste(`for the release\n${NPM}`)
    expect(editor().textContent).toContain('for the release')
    expect(everSaid()).not.toContain(NPM)
    expect(strip()?.textContent).toContain('NPM_TOKEN')
  })

  it('is text where no agent could ask for it', async () => {
    await render({ keepsKeysOut: false })
    await paste(NPM)
    expect(strip()).toBeNull()
    expect(editor().textContent).toBe(NPM)
  })

  it.each(['metaKey', 'ctrlKey'])(
    'pastes as text once with %s + Shift + V',
    async (modifier) => {
      await render()
      await act(async () => {
        editor().dispatchEvent(
          new KeyboardEvent('keydown', {
            key: 'V',
            shiftKey: true,
            [modifier]: true,
            bubbles: true,
          }),
        )
      })
      await paste(OTHER)
      expect(strip()).toBeNull()
      expect(editor().textContent).toContain(OTHER)
      await paste(NPM)
      expect(strip()?.textContent).toContain('NPM_TOKEN')
      expect(editor().textContent).not.toContain(NPM)
    },
  )

  it('holds the send until it is decided, and says so', async () => {
    await render({ initialText: 'publish it' })
    await paste(NPM)
    expect(strip()?.querySelector('[role=alert]')).toBeNull()
    await press('send message')
    expect(onSubmit).not.toHaveBeenCalled()
    expect(strip()?.querySelector('[role=alert]')?.textContent).toBe(
      'Keep the key out of the chat, paste it as it is or remove it, then send.',
    )
    await press('Keep out of the chat')
    await press('send message')
    expect(onSubmit).toHaveBeenCalledOnce()
    const { text } = onSubmit.mock.calls[0][0]
    expect(text).toContain(`publish it ${keptReference('NPM_TOKEN')}`)
    expect(text).not.toContain(NPM)
  })

  it('calls off an Enter that waits, also after the key is removed', async () => {
    const waits = { submitBlocked: true, holdSubmit: true }
    await render({ initialText: 'publish it', ...waits })
    await press('send message')
    button('waiting to send')
    await paste(NPM)
    button('send message')
    await press('NPM_TOKEN')
    await press('Remove')
    expect(strip()).toBeNull()
    await render({ initialText: 'publish it' })
    expect(onSubmit).not.toHaveBeenCalled()
    await press('send message')
    expect(onSubmit).toHaveBeenCalledOnce()
  })

  it('puts the name under a code block the draft ends with, not into it', async () => {
    await render({ initialText: '```\nnpm publish\n```' })
    await paste(NPM)
    await press('Keep out of the chat')
    await press('send message')
    const { text } = onSubmit.mock.calls[0][0]
    expect(text).toMatch(/npm publish\n```\s+NPM_TOKEN \(a secret/)
  })

  it('is still there after the composer was gone', async () => {
    await render()
    await paste(NPM)
    await act(async () => root.unmount())
    mountPane()
    await render()
    expect(strip()?.textContent).toContain('NPM_TOKEN')
  })

  it('goes into the draft only after a second yes', async () => {
    await render()
    await paste(NPM)
    await press('NPM_TOKEN')
    await press('Paste as is')
    expect(editor().textContent).toBe('')
    await press('Paste as is')
    expect(editor().textContent).toContain(NPM)
    expect(strip()).toBeNull()
  })

  it('keeps keys out of the editor history and saved text', async () => {
    let lexical: LexicalEditor | undefined
    await render({
      initialContent: (editor) => {
        lexical = editor
        $getRoot().append($createParagraphNode())
      },
    })
    await paste(`publish it\n${NPM}`)
    await press('Keep out of the chat')
    for (const command of [UNDO_COMMAND, REDO_COMMAND]) {
      await act(async () => {
        lexical?.dispatchCommand(command, undefined)
      })
      expect(lexical?.read(() => $getRoot().getTextContent())).not.toContain(
        NPM,
      )
    }
    expect(everSaid()).not.toContain(NPM)
    expect(JSON.stringify(Object.entries(localStorage))).not.toContain(NPM)
  })

  it.each([
    ['use', 'use NPM_TOKEN'],
    ['use (', 'use (NPM_TOKEN'],
    ['use_', 'use_ NPM_TOKEN'],
  ])('keeps the name separate after %s', async (before, sent) => {
    await render({ initialText: before })
    await paste(NPM)
    await press('Keep out of the chat')
    await press('send message')
    expect(onSubmit.mock.calls[0][0].text).toContain(sent)
  })

  it('asks which one is meant when two have the same name', async () => {
    await render()
    await paste(NPM)
    await paste(OTHER)
    expect(button(/^Keep all 2/).disabled).toBe(true)
    await act(async () => {
      ;[...document.querySelectorAll('[data-pasted-keys] button')]
        .filter((each) => each.textContent === 'NPM_TOKEN')
        .forEach((each, index) => {
          if (index === 1) (each as HTMLButtonElement).click()
        })
    })
    await press('Replace it')
    await press('Keep out of the chat')
    expectKept('NPM_TOKEN', OTHER)
  })
})

it('offers no keeping once the agent is one that cannot ask', async () => {
  await render()
  await paste(NPM)
  await render({ keepsKeysOut: false })
  expect(strip()?.textContent).toContain("This agent can't ask for a secret")
  expect(() => button('Keep out of the chat')).toThrow()
  await press('send message')
  expect(strip()?.querySelector('[role=alert]')?.textContent).toBe(
    'Paste the key as it is or remove it, then send.',
  )
})

it('is caught before it is known whether the agent can ask', async () => {
  await render({ keepsKeysOut: null })
  await paste(NPM)
  expect(strip()?.textContent).toContain('NPM_TOKEN')
  expect(everSaid()).not.toContain(NPM)
  expect(button('Keep out of the chat').disabled).toBe(true)
  await render()
  expect(button('Keep out of the chat').disabled).toBe(false)
})

it('waits with keeping while it is not known whether the agent can ask', async () => {
  await render()
  await paste(NPM)
  await render({ keepsKeysOut: null })
  expect(strip()?.textContent).not.toContain("can't ask")
  expect(button('Keep out of the chat').disabled).toBe(true)
})

it('keeps both names of one key', async () => {
  await render()
  await paste(`OPENAI_API_KEY=${NPM}\nEMBEDDINGS_KEY=${NPM}`)
  await press(/^Keep all 2/)
  expectKept('OPENAI_API_KEY', NPM)
  expectKept('EMBEDDINGS_KEY', NPM)
})

it('knows a key it has: pasted twice, and pasted again after it was kept', async () => {
  await render()
  await paste(NPM)
  await paste(NPM)
  expect(strip()?.textContent).not.toContain('already called')
  await press('Keep out of the chat')
  await paste(NPM)
  expect(strip()?.textContent).not.toContain('already called')
  await press('Keep out of the chat')
  expect(strip()).toBeNull()
  await paste(OTHER)
  expect(strip()?.textContent).toContain('already called NPM_TOKEN')
})

it('starts the hour only when the key is kept', async () => {
  vi.useFakeTimers()
  await render()
  await paste(NPM)
  act(() => vi.advanceTimersByTime(KEPT_MS))
  expect(strip()?.textContent).toContain('NPM_TOKEN')
  await press('Keep out of the chat')
  await paste(OTHER)
  act(() => vi.advanceTimersByTime(KEPT_MS - 1000))
  expectKept('NPM_TOKEN', NPM)
  act(() => vi.advanceTimersByTime(1000))
  expect(strip()?.textContent).toContain('NPM_TOKEN')
  expect(document.querySelector('[data-kept-key]')).toBeNull()
})
