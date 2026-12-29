// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { PROJECT_ICON_KINDS } from '@/lib/backend/project-icon'
import type { ChatProject } from '@/lib/backend/projects'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const engine = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => engine }))
const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=='
const picture = vi.hoisted(() => ({ from: vi.fn() }))
vi.mock('@/lib/project-icon-picture', () => ({
  PICTURE_ACCEPT: 'image/png',
  projectPictureFrom: picture.from,
}))

import { ProjectDialog, saveProject } from './ProjectDialog'

const acme: ChatProject = {
  id: 'prj_acme',
  name: 'acme',
  color: 'blue',
  folders: ['/work/acme'],
  created_at_ms: 0,
  updated_at_ms: 0,
}

let root: Root | null = null
let host: HTMLElement | null = null

async function render(
  project: ChatProject | null,
  kinds: readonly (typeof PROJECT_ICON_KINDS)[number][] = PROJECT_ICON_KINDS,
) {
  engine.call.mockReset()
  engine.call.mockImplementation(
    async (fn: string, payload: { icon?: { kind: string; data?: string } }) => {
      if (fn !== 'harness::projects::update') throw new Error('no engine')
      const { data: _bytes, ...icon } = payload.icon ?? { kind: 'none' }
      const stored =
        icon.kind === 'none'
          ? {}
          : {
              icon: icon.kind === 'picture' ? { ...icon, version: 'v1' } : icon,
            }
      return { project: { ...acme, ...stored }, moved: 0 }
    },
  )
  seedChatProjectsForTests([acme], 1, kinds)
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  await act(async () =>
    root?.render(
      <TooltipProvider delay={0}>
        <ProjectDialog
          open
          onOpenChange={vi.fn()}
          project={project}
          projects={[acme]}
          conversations={[]}
          save={saveProject}
        />
      </TooltipProvider>,
    ),
  )
}

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  seedChatProjectsForTests(null)
})

const row = () => document.querySelector('[data-project-icon-row]')
/** The last one in the page: the picker lies over the project dialog. */
const button = (text: string) =>
  [...document.querySelectorAll('button')]
    .filter(
      (b) => b.textContent === text || b.getAttribute('aria-label') === text,
    )
    .at(-1) as HTMLButtonElement
const click = (text: string) => act(async () => button(text).click())
const updates = () =>
  engine.call.mock.calls
    .filter(([fn]) => fn === 'harness::projects::update')
    .map(([, payload]) => payload)

function type(input: HTMLInputElement, value: string) {
  return act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

async function pickFile() {
  const input = document.querySelector<HTMLInputElement>('input[type="file"]')
  if (!input) throw new Error('no file input')
  Object.defineProperty(input, 'files', {
    configurable: true,
    value: [new File(['x'], 'logo.png', { type: 'image/png' })],
  })
  await act(async () => {
    input.dispatchEvent(new Event('change', { bubbles: true }))
  })
}

describe('the Icon row of Edit project', () => {
  it('is not there with a harness that takes no icon, nor for a new project', async () => {
    await render(acme, [])
    expect(row()).toBeNull()
    act(() => root?.unmount())
    host?.remove()
    await render(null)
    expect(row()).toBeNull()
  })

  it('leaves the icon out of an update that did not change it', async () => {
    await render({ ...acme, icon: { kind: 'emoji', emoji: '🦆' } })
    expect(row()?.textContent).toContain('🦆')
    await click('Save')
    expect(updates()).toEqual([{ id: 'prj_acme' }])
  })

  it('saves a symbol', async () => {
    await render(acme)
    expect(row()?.textContent).toContain('Automatic')
    expect(button('Automatic')).toBeUndefined()
    await click('Choose icon')
    await click('Rocket')
    expect(button('Rocket').getAttribute('aria-pressed')).toBe('true')
    await click('Use icon')
    expect(row()?.textContent).toContain('Rocket')
    expect(updates()).toEqual([])
    await click('Save')
    expect(updates()).toEqual([
      { id: 'prj_acme', icon: { kind: 'symbol', name: 'rocket' } },
    ])
  })

  it('saves a pasted emoji, and nothing that is none', async () => {
    await render(acme)
    await click('Choose icon')
    await click('Emoji')
    const field = document.querySelector<HTMLInputElement>(
      'input[aria-label="Custom emoji"]',
    ) as HTMLInputElement
    await type(field, 'duck')
    expect(button('Use icon').disabled).toBe(true)
    await type(field, '🦆🦆')
    await click('Use icon')
    await click('Save')
    expect(updates()).toEqual([
      { id: 'prj_acme', icon: { kind: 'emoji', emoji: '🦆' } },
    ])
  })

  it('offers the letters of the name, and saves only one or two', async () => {
    await render(acme)
    await click('Choose icon')
    await click('Letters')
    const field = document.querySelector<HTMLInputElement>(
      'input[aria-describedby$="-hint"]',
    ) as HTMLInputElement
    expect(field.value).toBe('AE')
    await type(field, 'abc')
    expect(field.getAttribute('aria-invalid')).toBe('true')
    expect(button('Use icon').disabled).toBe(true)
    await type(field, 'x1')
    await click('Use icon')
    expect(row()?.textContent).toContain('Letters X1')
    await click('Save')
    expect(updates()).toEqual([
      { id: 'prj_acme', icon: { kind: 'letters', text: 'X1' } },
    ])
  })

  it('saves a picture, and says when a file is none', async () => {
    await render(acme)
    await click('Choose icon')
    await click('Picture')
    expect(button('Use icon').disabled).toBe(true)
    picture.from.mockRejectedValueOnce(new Error("This picture can't be read."))
    await pickFile()
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(
      "This picture can't be read.",
    )
    picture.from.mockResolvedValueOnce(PNG)
    await pickFile()
    expect(document.querySelector('[role="alert"]')).toBeNull()
    await click('Use icon')
    expect(row()?.querySelector('img')?.getAttribute('src')).toBe(PNG)
    await click('Save')
    expect(updates()).toEqual([
      { id: 'prj_acme', icon: { kind: 'picture', data: PNG } },
    ])
  })

  it('goes back to the automatic icon', async () => {
    await render({ ...acme, icon: { kind: 'symbol', name: 'rocket' } })
    await click('Automatic')
    expect(button('Automatic')).toBeUndefined()
    expect(
      row()?.querySelector('[data-project-icon="letters"]')?.textContent,
    ).toBe('AE')
    await click('Save')
    expect(updates()).toEqual([{ id: 'prj_acme', icon: { kind: 'none' } }])
  })

  it('takes only the coloured folder', async () => {
    await render(acme)
    await click('Only the colour')
    expect(button('Only the colour')).toBeUndefined()
    expect(row()?.querySelector('[data-project-color="blue"]')).not.toBeNull()
    await click('Save')
    expect(updates()).toEqual([{ id: 'prj_acme', icon: { kind: 'folder' } }])
  })

  it('offers only the kinds the harness takes', async () => {
    await render(acme, ['emoji'])
    await click('Choose icon')
    expect(button('Symbols')).toBeUndefined()
    expect(button('Letters')).toBeUndefined()
    expect(button('Only the colour')).toBeUndefined()
    expect(button('Rocket').textContent).toBe('🚀')
  })

  it('has no picker where the harness takes only the folder', async () => {
    await render(acme, ['folder'])
    expect(button('Only the colour')).toBeDefined()
    expect(button('Choose icon')).toBeUndefined()
  })

  it('says when the harness kept everything but the icon', async () => {
    await render(acme)
    await click('Only the colour')
    // Set back to a version without icons while the dialog was open.
    engine.call.mockResolvedValue({ project: acme, moved: 0 })
    await click('Save')
    expect(row()?.textContent).toContain("didn't keep the icon")
  })

  it('forgets a picture that is still read when another tab opens', async () => {
    await render(acme)
    await click('Choose icon')
    await click('Picture')
    let done: (data: string) => void = () => {}
    picture.from.mockReturnValueOnce(
      new Promise<string>((resolve) => {
        done = resolve
      }),
    )
    await pickFile()
    await click('Letters')
    await click('Picture')
    picture.from.mockResolvedValueOnce('data:image/png;base64,SECOND')
    await pickFile()
    await act(async () => done('data:image/png;base64,FIRST'))
    await click('Use icon')
    await click('Save')
    expect(updates()[0].icon).toEqual({
      kind: 'picture',
      data: 'data:image/png;base64,SECOND',
    })
  })

  it("puts the harness's bad_icon under the row", async () => {
    await render({ ...acme, icon: { kind: 'symbol', name: 'rocket' } })
    engine.call.mockRejectedValue(
      new Error('{"code":"bad_icon","message":"Choose one emoji."}'),
    )
    await click('Automatic')
    await click('Save')
    expect(row()?.querySelector('[role="alert"]')?.textContent).toBe(
      'Choose one emoji.',
    )
  })
})
