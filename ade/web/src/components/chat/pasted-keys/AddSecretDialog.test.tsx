// @vitest-environment jsdom
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $isTextNode,
  type LexicalEditor,
} from 'lexical'
import { act } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { keptReference } from '@/lib/pasted-keys/store'
import {
  button,
  editor,
  everSaid,
  expectKept,
  FakeTransfer,
  mountPane,
  NPM,
  onSubmit,
  paste,
  press,
  render,
  root,
  setupComposer,
} from './composer-fixture'

setupComposer()

describe('"Add a secret" from the / menu', () => {
  /** Until `ready`, or for two seconds: what never comes is for the caller to say. */
  const until = async (ready: () => boolean) => {
    for (let left = 100; left > 0 && !ready(); left -= 1) {
      await act(async () => new Promise((done) => setTimeout(done, 20)))
    }
  }
  const offered = () =>
    [...document.querySelectorAll('[role=option]')].some((each) =>
      each.textContent?.includes('/secret'),
    )
  /** The draft with `/secr` typed into it, and Enter pressed on the menu. */
  async function pick(
    props: Parameters<typeof render>[0] = {},
    before = 'Publish it. /secr',
    after = '',
  ) {
    let lexical: LexicalEditor | undefined
    await render({
      initialContent: (instance) => {
        lexical = instance
        const p = $createParagraphNode()
        p.append($createTextNode(before + after))
        $getRoot().clear().append(p)
      },
      ...props,
    })
    // Only now: the menu hears what changes once it is there.
    await act(async () => {
      editor().focus()
      lexical?.update(
        () => {
          const words = $getRoot().getFirstDescendant()
          if ($isTextNode(words)) words.select(before.length, before.length)
        },
        { discrete: true },
      )
    })
    await until(offered)
    if (!offered()) return
    await act(async () => {
      const enter = { key: 'Enter', bubbles: true, cancelable: true }
      editor().dispatchEvent(new KeyboardEvent('keydown', enter))
    })
    await until(() => field('Value') !== null)
  }
  const field = (label: string) => {
    const id = [...document.querySelectorAll('label')].find(
      (each) => each.textContent === label,
    )?.htmlFor
    return document.getElementById(id ?? '') as HTMLInputElement
  }
  const type = (label: string, text: string) =>
    act(async () => {
      const proto = HTMLInputElement.prototype
      Object.getOwnPropertyDescriptor(proto, 'value')?.set?.call(
        field(label),
        text,
      )
      field(label).dispatchEvent(new Event('input', { bubbles: true }))
    })
  const SECRET = 'correct horse battery staple'

  beforeEach(() => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    )
  })

  it('keeps a secret of any kind, and only its name goes into the message', async () => {
    await pick()
    expect(field('Value').type).toBe('password')
    expect(button('Add to message').disabled).toBe(true)
    await type('Value', SECRET)
    await type('Name', 'shop password')
    expect(button('Add to message').disabled).toBe(true)
    await type('Name', 'shop_password')
    expect(document.documentElement.outerHTML).not.toContain(SECRET)
    await press('Add to message')
    expect(field('Value')).toBeNull()
    expect(editor().textContent?.trim()).toBe(
      `Publish it. ${keptReference('SHOP_PASSWORD')}`,
    )
    expect(everSaid()).not.toContain(SECRET)
    expect(onSubmit).not.toHaveBeenCalled()
    expectKept('SHOP_PASSWORD', SECRET)
  })

  it('names a known kind of key by itself', async () => {
    await pick()
    await type('Value', `export DEPLOY_KEY=${NPM}`)
    expect(field('Name').value).toBe('DEPLOY_KEY')
    expect(document.body.textContent).toContain(
      'Only the value of “DEPLOY_KEY=…” is kept.',
    )
    await press('Add to message')
    expectKept('DEPLOY_KEY', NPM)
  })

  it('takes no value of several lines, whose breaks the field would lose', async () => {
    await pick()
    for (const [kind, holder] of [
      ['paste', 'clipboardData'],
      ['drop', 'dataTransfer'],
    ]) {
      const event = new Event(kind, { bubbles: true, cancelable: true })
      const data = new FakeTransfer()
      data.setData('text/plain', 'first\nsecond\n')
      Object.defineProperty(event, holder, { value: data })
      await act(async () => void field('Value').dispatchEvent(event))
      expect(event.defaultPrevented).toBe(true)
      expect(document.querySelector('[role=alert]')?.textContent).toContain(
        'several lines',
      )
      await type('Value', kind)
      expect(document.querySelector('[role=alert]')).toBeNull()
    }
  })

  it('keeps only the value of a pasted NAME=value, says so, and all of it when asked', async () => {
    for (const whole of [false, true]) {
      await pick()
      await type('Value', 'DB_PASSWORD="hunter 2"')
      expect(field('Name').value).toBe('DB_PASSWORD')
      expect(document.body.textContent).toContain(
        'Only the value of “DB_PASSWORD=…” is kept.',
      )
      if (whole) {
        await press('Keep all of it')
        // Its start may be part of a password: it doesn't go into the message.
        expect(field('Name').value).toBe('')
        await type('Name', 'DB_PASSWORD')
      }
      await press('Add to message')
      expectKept('DB_PASSWORD', whole ? 'DB_PASSWORD="hunter 2"' : 'hunter 2')
      await act(async () => root.unmount())
      mountPane()
    }
    // Looks like one, and is none.
    await pick()
    await type('Value', 'QUJD==')
    expect(document.body.textContent).not.toContain('Only the value of')
  })

  it('asks again about the next text, and says when a comment is left out', async () => {
    await pick()
    await type('Value', 'A_KEY=x')
    await press('Keep all of it')
    expect(document.body.textContent).not.toContain('Only the value of')
    const paste = new Event('paste', { bubbles: true, cancelable: true })
    const data = new FakeTransfer()
    data.setData('text/plain', 'DB_PASSWORD=y #1')
    Object.defineProperty(paste, 'clipboardData', { value: data })
    await act(async () => void field('Value').dispatchEvent(paste))
    await type('Value', 'DB_PASSWORD=y #1')
    expect(document.body.textContent).toContain(
      'Only the value of “DB_PASSWORD=…” is kept, without the comment behind it.',
    )
    await press('Add to message')
    expectKept('DB_PASSWORD', 'y')
  })

  it('takes a new value under a name it keeps, says so, and leaves the spaces at its ends', async () => {
    await pick()
    await type('Value', 'mistyped')
    await type('Name', 'SHOP_PASSWORD')
    expect(document.body.textContent).not.toContain('Takes the place')
    await press('Add to message')
    await act(async () => root.unmount())
    mountPane()
    await pick()
    await type('Value', ` ${SECRET} `)
    await type('Name', 'SHOP_PASSWORD')
    expect(document.body.textContent).toContain(
      'Takes the place of the SHOP_PASSWORD this chat has now.',
    )
    await press('Add to message')
    expectKept('SHOP_PASSWORD', ` ${SECRET} `)
  })

  it('takes no name a pasted key has that nobody decided on', async () => {
    await render()
    await paste(NPM)
    await act(async () => root.unmount())
    mountPane()
    await pick()
    await type('Value', SECRET)
    await type('Name', 'NPM_TOKEN')
    expect(document.body.textContent).toContain('Decide on it first.')
    expect(button('Add to message').disabled).toBe(true)
  })

  it('writes the name where the caret was', async () => {
    await pick({}, 'Log in with /secr', ' and publish.')
    await type('Value', SECRET)
    await type('Name', 'SHOP_PASSWORD')
    await press('Add to message')
    expect(editor().textContent).toBe(
      `Log in with ${keptReference('SHOP_PASSWORD')} and publish.`,
    )
  })

  it('leaves nothing in the field when it is closed without adding', async () => {
    await pick()
    await type('Value', SECRET)
    const input = field('Value')
    await press('Cancel')
    expect(field('Value')).toBeNull()
    expect(input.value).toBe('')
  })

  it('closes when the agent becomes one that cannot ask', async () => {
    await pick()
    expect(field('Value')).not.toBeNull()
    await render({ keepsKeysOut: false })
    expect(field('Value')).toBeNull()
    await render()
    expect(field('Value')).toBeNull()
  })

  it('is not offered where no agent could ask for it', async () => {
    await pick({ keepsKeysOut: false })
    expect(field('Value')).toBeNull()
    // Offered, it would have been picked, and its text gone.
    expect(editor().textContent).toBe('Publish it. /secr')
  })
})
