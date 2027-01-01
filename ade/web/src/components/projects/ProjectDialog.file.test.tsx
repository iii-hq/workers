// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@/components/chat/DirectoryPicker', () => ({
  DirectoryPicker: ({ onChange }: { onChange: (dir: string) => void }) => (
    <button type="button" onClick={() => onChange('/work/acme')}>
      Add folder
    </button>
  ),
}))
const engine = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => engine }))

import { ProjectDialog } from './ProjectDialog'

const FILE = 'shell::workspace::project-file'
const said = {
  path: '/work/acme/iii.project.json',
  name: 'Acme Web',
  color: 'teal',
  icon: null,
  ignored: [],
  error: null,
}
const billing: ChatProject = {
  id: 'prj_billing',
  name: 'billing',
  color: 'blue',
  folders: ['/work/billing'],
  created_at_ms: 0,
  updated_at_ms: 0,
}

let root: Root | null = null
let host: HTMLElement | null = null
/** What the ide answers; a test can hold it back. */
let answer: () => Promise<unknown>

async function render(
  props: Partial<Parameters<typeof ProjectDialog>[0]> = {},
) {
  const save = vi.fn(async (input: { name: string }) => ({
    project: { ...billing, id: 'prj_new', name: input.name },
    moved: 0,
  }))
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  await act(async () =>
    root?.render(
      <TooltipProvider delay={0}>
        <ProjectDialog
          open
          onOpenChange={vi.fn()}
          projects={[billing]}
          conversations={[]}
          initialFolders={['/work/acme']}
          save={save as never}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
  return save
}

function close() {
  act(() => root?.unmount())
  host?.remove()
  root = null
}

beforeEach(() => {
  setChatCapabilitiesForTests({ projectFiles: true })
  answer = async () => said
  engine.call.mockReset()
  engine.call.mockImplementation(async (fn: string) => {
    if (fn === FILE) return answer()
    throw new Error('no engine in tests')
  })
})
afterEach(() => {
  close()
  setChatCapabilitiesForTests(null)
})

const dialog = () => document.querySelector('[role="dialog"]') as HTMLElement
const nameInput = () =>
  dialog().querySelector('input[name="project-name"]') as HTMLInputElement
const color = () =>
  dialog()
    .querySelector('[role="radio"][aria-checked="true"]')
    ?.getAttribute('aria-label')
const note = () =>
  dialog().querySelector('[data-project-file-note]')?.textContent
/** A button or a swatch, by its text or its label. */
const click = (text: string) =>
  act(async () => {
    const all = dialog().querySelectorAll<HTMLElement>('button, [role="radio"]')
    const wanted = [...all].find(
      (one) =>
        one.textContent?.trim() === text ||
        one.getAttribute('aria-label') === text,
    )
    if (!wanted) throw new Error(`no ${text}`)
    wanted.click()
  })
const type = (value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(nameInput(), value)
    nameInput().dispatchEvent(new Event('input', { bubbles: true }))
  })
const asked = () => engine.call.mock.calls.filter(([fn]) => fn === FILE)

/** Holds the ide's answer back until it is let go. */
function late() {
  let give: (value: unknown) => void = () => {}
  const coming = new Promise((resolve) => {
    give = resolve
  })
  answer = () => coming
  return () => act(async () => give(said))
}

describe("New project with a repository's own file", () => {
  it('starts with its name and colour, and creates with them', async () => {
    const save = await render()
    expect(nameInput().value).toBe('Acme Web')
    expect(color()).toBe('Aqua, selected')
    await click('Create project')
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ name: 'Acme Web', color: 'teal' }),
    )
  })

  it('reads it once a folder is added, and forgets it with the folder', async () => {
    await render({ initialFolders: [] })
    expect(asked()).toEqual([])
    await click('Create project')
    expect(dialog().textContent).toContain('Name is required')
    await click('Add folder')
    expect(asked()).toEqual([[FILE, { folders: ['/work/acme'] }]])
    expect(nameInput().value).toBe('Acme Web')
    expect(dialog().textContent).not.toContain('Name is required')
    await click('Remove /work/acme')
    expect(nameInput().value).toBe('')
    expect(color()).toBe('Lavender, selected')
  })

  it('never writes over what a person chose', async () => {
    const give = late()
    const save = await render()
    await type('Mine')
    await click('Rose')
    await give()
    expect(nameInput().value).toBe('Mine')
    expect(color()).toBe('Rose, selected')
    // Emptied on purpose is a choice, too.
    await type('')
    expect(nameInput().value).toBe('')
    await type('Mine')
    await click('Create project')
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ name: 'Mine', color: 'rose' }),
    )
  })

  it('fills in only the one a person left', async () => {
    const give = late()
    await render()
    await click('Rose')
    await give()
    expect(nameInput().value).toBe('Acme Web')
    expect(color()).toBe('Rose, selected')
  })

  it('is written over by whoever types right away', async () => {
    const give = late()
    await render()
    await act(async () => nameInput().focus())
    await give()
    const input = nameInput()
    expect([input.selectionStart, input.selectionEnd]).toEqual([0, 8])
  })

  it('goes with its folder, before the next answer is there', async () => {
    await render({ initialFolders: ['/work/acme', '/work/api'] })
    expect(nameInput().value).toBe('Acme Web')
    late()
    await click('Remove /work/acme')
    expect(nameInput().value).toBe('')
    expect(color()).toBe('Lavender, selected')
  })

  it('stays a suggestion when creating fails', async () => {
    const save = vi.fn(async () => {
      throw new Error('no')
    })
    await render({ save: save as never })
    await click('Create project')
    expect(save).toHaveBeenCalled()
    expect(nameInput().value).toBe('Acme Web')
    await click('Remove /work/acme')
    expect(nameInput().value).toBe('')
  })

  it('leaves out a name another project has', async () => {
    await render({ projects: [{ ...billing, name: 'ACME WEB' }] })
    expect(nameInput().value).toBe('')
    expect(color()).toBe('Aqua, selected')
  })

  it('leaves its mistakes to "Edit project"', async () => {
    answer = async () => ({
      ...said,
      ignored: [{ field: 'env', reason: 'x' }],
    })
    await render()
    expect(nameInput().value).toBe('Acme Web')
    expect(note()).toBeUndefined()
  })

  it.each([
    ['no file', async () => ({ ...said, path: null, name: null, color: null })],
    ['a failed call', async () => Promise.reject(new Error('too late'))],
  ])('is as before with %s', async (_, says) => {
    answer = says
    await render()
    expect(asked()).toHaveLength(1)
    expect(nameInput().value).toBe('')
    expect(color()).toBe('Lavender, selected')
  })

  it('is as before with an older ide, which is never asked', async () => {
    setChatCapabilitiesForTests({ projectIcons: true })
    await render()
    expect(asked()).toEqual([])
    expect(nameInput().value).toBe('')
    expect(color()).toBe('Lavender, selected')
  })
})

describe("Edit project with a repository's own file", () => {
  const edit = { project: billing, initialFolders: undefined }

  it('changes nothing, and says nothing when all of it counts', async () => {
    const save = await render(edit)
    expect(asked()).toEqual([[FILE, { folders: ['/work/billing'] }]])
    expect(nameInput().value).toBe('billing')
    expect(color()).toBe('Sky, selected')
    expect(note()).toBeUndefined()
    await click('Save')
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        changed: expect.objectContaining({ name: false, color: false }),
      }),
    )
  })

  it('names what was left out, a few of many', async () => {
    const reason = "a repository can't set this"
    const fields = ['env', 'keys', 'folders', 'mcp', 'account']
    const ignored = fields.map((field) => ({ field, reason }))
    answer = async () => ({ ...said, ignored: ignored.slice(0, 1) })
    await render(edit)
    expect(note()).toBe(`Left out of iii.project.json: "env" (${reason})`)
    close()
    answer = async () => ({ ...said, ignored, more_ignored: 5 })
    await render(edit)
    expect(note()).toBe(
      `Left out of iii.project.json: "env" (${reason}), "keys" (${reason}), "folders" (${reason}), 7 more`,
    )
  })

  it('says why nothing counts', async () => {
    const error = 'line 3: expected `,` or `}`'
    answer = async () => ({ path: '/work/billing/t3.json', error })
    await render(edit)
    expect(note()).toBe(`Nothing in t3.json counts: ${error}`)
  })
})
