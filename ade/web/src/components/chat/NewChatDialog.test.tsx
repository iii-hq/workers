// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { NewChatStart } from '@/components/projects/AskProject'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { saveLastModel } from '@/lib/storage'
import { registerExtComposerAction } from '@/lib/ui-slots'
import { NewChatDialog } from './NewChatDialog'

const picker = vi.hoisted(() => ({
  pick: undefined as undefined | ((id: string) => void),
  profile: undefined as undefined | ((profile: object) => void),
}))
// Its menu needs a browser; here a test picks through its own handler.
vi.mock('./ModelPicker', () => ({
  ModelPicker: ({ onChange }: { onChange: (id: string) => void }) => {
    picker.pick = onChange
    return null
  },
}))

vi.mock('./AgentProfilePicker', () => ({
  AgentProfilePicker: ({
    onAgentProfileChange,
  }: {
    onAgentProfileChange: (profile: object) => void
  }) => {
    picker.profile = onAgentProfileChange
    return null
  },
}))

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let root: Root | null = null
const offs: Array<() => void> = []
afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  for (const off of offs.splice(0)) off()
  document.body.replaceChildren()
})

async function mount(start?: NewChatStart) {
  const onCreate = vi.fn()
  const onOpenFull = vi.fn()
  const container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  await act(async () =>
    root?.render(
      <NewChatDialog
        open
        onOpenChange={vi.fn()}
        modelOptions={[]}
        catalogLoading={false}
        onCreate={onCreate}
        onOpenFull={onOpenFull}
        start={start}
      />,
    ),
  )
  return { onCreate, onOpenFull }
}

const byLabel = (label: string) =>
  document.body.querySelector<HTMLElement>(`[aria-label="${label}"]`)

async function type(text: string) {
  const field = document.body.querySelector('textarea') as HTMLTextAreaElement
  const setter = Object.getOwnPropertyDescriptor(
    HTMLTextAreaElement.prototype,
    'value',
  )?.set
  await act(async () => {
    setter?.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('NewChatDialog', () => {
  it('offers attach and the injected mic beside Create', async () => {
    offs.push(
      registerExtComposerAction({
        id: 'voice-dictate',
        scope: 'voice',
        path: 'voice/page.js',
        render: () => <button type="button" aria-label="Dictate" />,
      }),
    )
    await mount()
    expect(byLabel('attach files')).not.toBeNull()
    expect(byLabel('Dictate')).not.toBeNull()
  })

  it('carries the draft into a full chat without sending it', async () => {
    const { onCreate, onOpenFull } = await mount()
    await type('Add tags to bookmarks')
    await act(async () => byLabel('Open as a full chat')?.click())
    expect(onCreate).not.toHaveBeenCalled()
    expect(onOpenFull).toHaveBeenCalledWith(
      expect.objectContaining({
        text: 'Add tags to bookmarks',
        attachments: [],
      }),
    )
  })

  it('keeps a message for a project that is still being cloned', async () => {
    const web = {
      id: 'web',
      name: 'web',
      color: 'teal' as const,
      folders: ['/w/web'],
      created_at_ms: 1,
      updated_at_ms: 1,
    }
    seedChatProjectsForTests([
      {
        ...web,
        clone: {
          id: 'c1',
          url: '',
          path: '/w/web',
          state: 'running',
          revision: 1,
          heard_at: 1,
          started_at: 1,
        },
      },
    ])
    offs.push(() => seedChatProjectsForTests(null))
    const { onCreate } = await mount({
      workingDir: '/w/web',
      noProject: false,
      text: '',
      files: [],
    })
    await type('Add tags to bookmarks')
    const create = () =>
      [...document.querySelectorAll('button')].find((each) =>
        each.textContent?.startsWith('Create'),
      )
    expect(document.body.textContent).toContain('Cloning web')
    expect(create()?.disabled).toBe(true)
    await act(async () =>
      document
        .querySelector('textarea')
        ?.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
        ),
    )
    expect(onCreate).not.toHaveBeenCalled()
    expect(document.querySelector('textarea')?.value).toBe(
      'Add tags to bookmarks',
    )
    await act(async () => seedChatProjectsForTests([web]))
    await act(async () => create()?.click())
    expect(onCreate).toHaveBeenCalledTimes(1)
  })

  it('opens on the project picked before it, with what was pasted', async () => {
    const { onOpenFull } = await mount({
      workingDir: '/w/web',
      noProject: false,
      text: 'a stack trace',
      files: [new File(['x'], 'notes.txt', { type: 'text/plain' })],
    })
    await vi.waitFor(async () => {
      await act(async () => new Promise((done) => setTimeout(done, 5)))
      expect(byLabel('Attachments')).not.toBeNull()
    })
    await act(async () => byLabel('Open as a full chat')?.click())
    expect(onOpenFull).toHaveBeenCalledWith(
      expect.objectContaining({
        text: 'a stack trace',
        workingDir: '/w/web',
        attachments: [expect.objectContaining({ name: 'notes.txt' })],
      }),
    )
  })

  it('calls a second file of the same name by one of its own', async () => {
    const shot = () => new File(['x'], 'image.png', { type: 'image/png' })
    const { onOpenFull } = await mount({
      workingDir: '/w/web',
      noProject: false,
      text: 'before and after',
      files: [shot(), shot()],
    })
    await vi.waitFor(async () => {
      await act(async () => new Promise((done) => setTimeout(done, 5)))
      expect(byLabel('Attachments')).not.toBeNull()
    })
    await act(async () => byLabel('Open as a full chat')?.click())
    expect(onOpenFull).toHaveBeenCalledWith(
      expect.objectContaining({
        attachments: [
          expect.objectContaining({ name: 'image.png' }),
          expect.objectContaining({ name: 'image-2.png' }),
        ],
      }),
    )
  })

  /** A file that is read only once the test says so. */
  const slowFile = () => {
    const file = new File(['x'], 'notes.txt', { type: 'text/plain' })
    let reader: FileReader | undefined
    const slow = vi
      .spyOn(FileReader.prototype, 'readAsDataURL')
      .mockImplementation(function (this: FileReader) {
        reader = this
      })
    return {
      file,
      asked: () => reader !== undefined,
      arrive: () => {
        slow.mockRestore()
        reader?.readAsDataURL(file)
      },
    }
  }

  it.each([
    ['Create', 'onCreate'],
    ['Open as a full chat', 'onOpenFull'],
  ] as const)(
    'waits with %s for a pasted file that is still read',
    async (label, left) => {
      const { file, arrive } = slowFile()
      const calls = await mount({
        workingDir: '/w/web',
        noProject: false,
        text: 'a stack trace',
        files: [file],
      })
      const button = () =>
        byLabel(label) ??
        [...document.body.querySelectorAll('button')].find((b) =>
          b.textContent?.startsWith(label),
        )
      await act(async () => button()?.click())
      expect(calls[left]).not.toHaveBeenCalled()
      arrive()
      await vi.waitFor(async () => {
        await act(async () => new Promise((done) => setTimeout(done, 5)))
        expect(calls[left]).toHaveBeenCalledOnce()
      })
      expect(calls[left]).toHaveBeenCalledWith(
        expect.objectContaining({
          text: 'a stack trace',
          attachments: [expect.objectContaining({ name: 'notes.txt' })],
        }),
      )
    },
  )

  it('sends once when Enter comes just as the file has arrived', async () => {
    const { file, arrive } = slowFile()
    const { onCreate } = await mount({
      workingDir: null,
      noProject: false,
      text: 'look at this',
      files: [file],
    })
    const enter = () =>
      document.body
        .querySelector('textarea')
        ?.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
        )
    await act(async () => enter())
    // Outside `act`, as a browser does it: drawn first, effects after that.
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', false)
    const drawn = new MutationObserver(() => {
      if (byLabel('Attachments')) enter()
    })
    drawn.observe(document.body, { childList: true, subtree: true })
    arrive()
    await vi.waitFor(() => expect(onCreate).toHaveBeenCalled())
    await new Promise((done) => setTimeout(done, 30))
    drawn.disconnect()
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    expect(onCreate).toHaveBeenCalledOnce()
  })

  it('sends once when Enter comes twice before it has closed', async () => {
    const { onCreate } = await mount()
    await type('look at this')
    const enter = () =>
      document.body
        .querySelector('textarea')
        ?.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
        )
    await act(async () => {
      enter()
      enter()
    })
    expect(onCreate).toHaveBeenCalledOnce()
  })

  it('waits for a file of the attach button too', async () => {
    const { file, arrive } = slowFile()
    const { onOpenFull } = await mount()
    const input = document.body.querySelector('input[type="file"]')
    Object.defineProperty(input, 'files', { value: [file] })
    await act(async () =>
      input?.dispatchEvent(new Event('change', { bubbles: true })),
    )
    await act(async () => byLabel('Open as a full chat')?.click())
    expect(onOpenFull).not.toHaveBeenCalled()
    arrive()
    await vi.waitFor(async () => {
      await act(async () => new Promise((done) => setTimeout(done, 5)))
      expect(onOpenFull).toHaveBeenCalledOnce()
    })
    expect(onOpenFull.mock.calls[0]?.[0].attachments).toHaveLength(1)
  })

  describe('a file that cannot be read', () => {
    // As a browser has it for a file that was deleted or locked: it has a
    // name and a size, and only its bytes are refused.
    const lost = (name: string, type = '') => {
      const file = new File(['x'], name, { type })
      const refused = new DOMException('it is gone', 'NotReadableError')
      Object.defineProperty(file, 'slice', {
        value: () => ({ arrayBuffer: () => Promise.reject(refused) }),
      })
      return file
    }
    const notice = () =>
      document.body.querySelector('[role="alert"]')?.textContent
    const settled = (check: () => void) =>
      vi.waitFor(async () => {
        await act(async () => new Promise((done) => setTimeout(done, 5)))
        check()
      })
    const create = () =>
      [...document.body.querySelectorAll('button')].find((b) =>
        b.textContent?.startsWith('Create'),
      )
    const names = (draft: { attachments: { name: string }[] }) =>
      draft.attachments.map((attachment) => attachment.name)

    it('is named, and the message goes without it only when told', async () => {
      const slow = slowFile()
      const { onCreate } = await mount({
        workingDir: null,
        noProject: false,
        text: 'look at these',
        files: [
          lost('gone.txt', 'text/plain'),
          slow.file,
          lost('plan.pdf', 'application/pdf'),
          new File(['x'], 'blob.bin'),
        ],
      })
      await act(async () => create()?.click())
      await settled(() => expect(slow.asked()).toBe(true))
      slow.arrive()
      await settled(() =>
        expect(notice()).toBe(
          "Couldn't read gone.txt, plan.pdf, so they aren't attached. Attach them again, or go on without.",
        ),
      )
      // The press from before the bad news is not a yes to it, and neither is
      // a key that is still held down.
      const enter = (repeat: boolean) =>
        act(async () =>
          document.body.querySelector('textarea')?.dispatchEvent(
            new KeyboardEvent('keydown', {
              key: 'Enter',
              bubbles: true,
              repeat,
            }),
          ),
        )
      await enter(true)
      expect(onCreate).not.toHaveBeenCalled()
      await enter(false)
      expect(onCreate).toHaveBeenCalledOnce()
      expect(names(onCreate.mock.calls[0]?.[0])).toEqual([
        'notes.txt',
        'blob.bin',
      ])
    })

    it('stays named until it is attached after all', async () => {
      const { onCreate } = await mount({
        workingDir: null,
        noProject: false,
        text: 'look at this',
        files: [lost('plan.pdf')],
      })
      const gone =
        "Couldn't read plan.pdf, so it isn't attached. Attach it again, or go on without."
      await settled(() => expect(notice()).toBe(gone))
      const input = document.body.querySelector('input[type="file"]')
      const pick = async (file: File) => {
        Object.defineProperty(input, 'files', {
          value: [file],
          configurable: true,
        })
        await act(async () =>
          input?.dispatchEvent(new Event('change', { bubbles: true })),
        )
      }
      await pick(new File(['x'], 'other.bin'))
      await settled(() => expect(byLabel('Attachments')).not.toBeNull())
      expect(notice()).toBe(gone)
      await pick(new File(['x'], 'plan.pdf'))
      await settled(() => expect(notice()).toBeUndefined())
      await act(async () => create()?.click())
      expect(names(onCreate.mock.calls[0]?.[0])).toEqual([
        'other.bin',
        'plan.pdf',
      ])
    })
  })

  it('keeps what is written when the model list is read again', async () => {
    await mount()
    await type('half a thought')
    await act(async () =>
      root?.render(
        <NewChatDialog
          open
          onOpenChange={vi.fn()}
          modelOptions={[{ id: 'maker::model', label: 'Model' } as never]}
          catalogLoading={false}
          onCreate={vi.fn()}
        />,
      ),
    )
    expect(document.querySelector('textarea')?.value).toBe('half a thought')
  })

  describe('the model', () => {
    const offer = (...ids: string[]) =>
      ids.map((id) => ({ id, label: id, provider: 'maker' }) as never)
    const last = 'maker::last'
    const other = 'maker::other'
    const show = async (options: never[], onOpenFull = vi.fn()) => {
      await act(async () =>
        root?.render(
          <NewChatDialog
            open
            onOpenChange={vi.fn()}
            modelOptions={options}
            catalogLoading={false}
            onCreate={vi.fn()}
            onOpenFull={onOpenFull}
          />,
        ),
      )
      return async () => {
        await act(async () => byLabel('Open as a full chat')?.click())
        return onOpenFull.mock.lastCall?.[0]
      }
    }
    const mountWith = async (...ids: string[]) => {
      localStorage.clear()
      saveLastModel(last)
      root = createRoot(
        document.body.appendChild(document.createElement('div')),
      )
      return show(offer(...ids))
    }

    it('is the last one again once that is offered, and the text stays', async () => {
      await mountWith(other)
      await type('half a thought')
      const result = await show(offer(other, last))
      expect(await result()).toMatchObject({
        model: last,
        text: 'half a thought',
      })
    })

    it("is the profile's, also when that names it without the provider", async () => {
      const result = await mountWith(other, last)
      await act(async () => picker.profile?.({ id: 'p', model: 'other' }))
      expect((await result()).model).toBe(other)
    })

    it('stays the picked one, also when that was missing for a moment', async () => {
      await mountWith(other, last, 'maker::third')
      await act(async () => picker.pick?.(other))
      await show(offer('maker::third', last))
      const result = await show(offer(last, other))
      expect((await result()).model).toBe(other)
    })

    it('is the last one when the picked one is gone', async () => {
      await mountWith(other, last, 'maker::third')
      await act(async () => picker.pick?.(other))
      const result = await show(offer('maker::third', last))
      expect((await result()).model).toBe(last)
    })
  })
})
