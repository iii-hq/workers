// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Composer } from './Composer'

let root: Root
const onAttachmentsChange = vi.fn()

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  onAttachmentsChange.mockReset()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <Composer
        model="made-up::model"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
        onAttachmentsChange={onAttachmentsChange}
      />,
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
    document.querySelector('[contenteditable="true"]')?.dispatchEvent(event)
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
const notice = () =>
  document.querySelector('[data-attach-notice] p')?.textContent
const attached = () =>
  onAttachmentsChange.mock.lastCall?.[0].map(
    ({ name }: { name: string }) => name,
  )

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
  expect(attached()).toEqual(['plan.txt'])
  expect(notice()).toContain('2 folders were not attached: notes, old.')
  await bring('drop', [file('more.txt')], [])
  expect(attached()).toEqual(['plan.txt', 'more.txt'])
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

it('takes files as before where the browser does not say what they are', async () => {
  await bring('drop', [file('plan.txt')], [], false)
  expect(attached()).toEqual(['plan.txt'])
  expect(notice()).toBeUndefined()
})
