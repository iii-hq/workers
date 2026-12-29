// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { RichComposerFromProps } from './like-classic/props.fixture'

let root: Root
const onAttachmentsChange = vi.fn()
const onSubmit = vi.fn()

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: false,
    media,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [nowhere],
      getBoundingClientRect: () => nowhere,
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  vi.clearAllMocks()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <TooltipProvider>
        <RichComposerFromProps
          model="made-up::model"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          onAttachmentsChange={onAttachmentsChange}
        />
      </TooltipProvider>,
    ),
  )
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const file = (name: string) => new File(['x'], name, { type: 'text/plain' })
/** What a browser hands over for a folder: a file with its name. */
const folder = (name: string) => new File([], name)

/** `items` are missing where a browser doesn't say what came. */
const bring = (
  how: 'drop' | 'paste',
  files: File[],
  folders: File[],
  items = true,
) =>
  act(async () => {
    const all = [...files, ...folders]
    const data = {
      types: ['Files'],
      files: all,
      items: items
        ? [
            { kind: 'string' },
            ...all.map((each) => ({
              kind: 'file',
              webkitGetAsEntry: () => ({ isDirectory: folders.includes(each) }),
            })),
          ]
        : [],
    }
    const event = new Event(how, { bubbles: true, cancelable: true })
    Object.assign(event, { dataTransfer: data, clipboardData: data })
    document.querySelector('.composer-rich')?.dispatchEvent(event)
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
const notice = () => document.querySelector('[role="alert"] p')?.textContent
const attached = () =>
  onAttachmentsChange.mock.lastCall?.[0].map(
    ({ name }: { name: string }) => name,
  )
/** Until these files are read and attached, however busy the machine is. */
const attaches = (names: string[]) =>
  vi.waitFor(async () => {
    await act(() => new Promise((resolve) => setTimeout(resolve, 5)))
    expect(attached()).toEqual(names)
  })

it.each(['drop', 'paste'] as const)(
  'says that a folder is not attached, on a %s',
  async (how) => {
    await bring(how, [], [folder('notes')])
    expect(notice()).toBe(
      'notes is a folder, so it was not attached. Attach the files in it, or write its path in your message.',
    )
    expect(onAttachmentsChange).not.toHaveBeenCalled()
  },
)

it('attaches the files that come with a folder', async () => {
  await bring('drop', [file('plan.txt')], [folder('notes'), folder('old')])
  await attaches(['plan.txt'])
  expect(notice()).toContain('2 folders were not attached: notes, old.')
  await bring('drop', [file('more.txt')], [])
  await attaches(['plan.txt', 'more.txt'])
  expect(notice()).toBeUndefined()
})

it('says both when a file is too big as well', async () => {
  const big = file('film.mov')
  Object.defineProperty(big, 'size', { value: 72 * 1024 * 1024 })
  await bring('drop', [big], [folder('notes')])
  expect(notice()).toMatch(/^film\.mov is 72 MB\..* notes is a folder,/)
  await bring('drop', [], [folder('old')])
  expect(notice()).toMatch(/^old is a folder,/)
})

it('does not send without a folder that was dropped with a file', async () => {
  const add = bring('drop', [file('plan.txt')], [folder('notes')])
  document.querySelector<HTMLElement>('[aria-label="send message"]')?.click()
  await add
  expect(onSubmit).not.toHaveBeenCalled()
  await attaches(['plan.txt'])
  expect(notice()).toMatch(/^notes is a folder,/)
})

it('takes files as before where the browser does not say what they are', async () => {
  await bring('drop', [file('plan.txt')], [], false)
  await attaches(['plan.txt'])
  expect(notice()).toBeUndefined()
})

// Prevents: a file that is read slowly bringing back the notice of its drop.
it('keeps the notice of the last drop when an earlier file is read late', async () => {
  const reads: FileReader[] = []
  vi.stubGlobal(
    'FileReader',
    class {
      constructor() {
        reads.push(this as unknown as FileReader)
      }
      readAsDataURL() {}
    },
  )
  await bring('drop', [file('plan.txt')], [folder('old')])
  await bring('drop', [], [folder('new')])
  await act(async () => {
    for (const read of reads) read.onload?.({} as ProgressEvent<FileReader>)
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
  await attaches(['plan.txt'])
  expect(notice()).toMatch(/^new is a folder,/)
})
