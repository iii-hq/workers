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
  })
const notice = () =>
  document.querySelector('[data-attach-notice] p')?.textContent
const attached = () =>
  onAttachmentsChange.mock.lastCall?.[0].map(
    ({ name }: { name: string }) => name,
  )
/** Until the notice stands there. */
const says = (what: string | RegExp) =>
  vi.waitFor(async () => {
    await act(async () => {})
    if (typeof what === 'string') expect(notice()).toBe(what)
    else expect(notice()).toMatch(what)
  })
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
    await says(
      'notes is a folder, so it was not attached. Attach the files in it, or write its path in your message.',
    )
    // A file after it, or the folder could still be on its way.
    await bring(how, [file('plan.txt')], [])
    await attaches(['plan.txt'])
  },
)

it('attaches the files that come with a folder', async () => {
  await bring('drop', [file('plan.txt')], [folder('notes'), folder('old')])
  await attaches(['plan.txt'])
  await says(/2 folders were not attached: notes, old\./)
  await bring('drop', [file('more.txt')], [])
  await attaches(['plan.txt', 'more.txt'])
  expect(notice()).toBeUndefined()
})

it('says both when a file is too big as well', async () => {
  const big = file('film.mov')
  Object.defineProperty(big, 'size', { value: 72 * 1024 * 1024 })
  await bring('drop', [big], [folder('notes')])
  await says(/^film\.mov is 72 MB\..* notes is a folder,/)
  await bring('drop', [], [folder('old')])
  await says(/^old is a folder,/)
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
  await says(/^new is a folder,/)
  await act(async () => {
    for (const read of reads) read.onload?.({} as ProgressEvent<FileReader>)
  })
  await attaches(['plan.txt'])
  await says(/^new is a folder,/)
})
