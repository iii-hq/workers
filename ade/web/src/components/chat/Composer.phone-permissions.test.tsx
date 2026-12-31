// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { claudeCodePermissions } from '@/lib/chat-permissions'
import { Composer } from './Composer'

let root: Root | null = null

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // A phone: every layout query matches.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: true,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  if (root) await act(async () => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const pick = vi.fn()
async function render(props: Partial<ComponentProps<typeof Composer>> = {}) {
  pick.mockClear()
  await act(async () =>
    root?.render(
      <Composer
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={pick}
        onSubmit={vi.fn()}
        {...props}
      />,
    ),
  )
}
const shown = () =>
  document
    .querySelector('.composer-shell [data-permission-button]')
    ?.getAttribute('aria-label') ?? null
/** Its page with the choice, or the settings behind it. */
const sheetIsOpen = () =>
  /Control when functions require your approval|Chat settings/.test(
    document.body.textContent ?? '',
  )
/** Folded, the box says only what stands out. */
const open = () =>
  act(async () =>
    document.querySelector<HTMLElement>('.composer-editor')?.focus(),
  )
const press = async (label: string) => {
  const button = [
    ...document.querySelectorAll<HTMLElement>('button, label, [role="radio"]'),
  ].find(
    (el) =>
      el.getAttribute('aria-label') === label ||
      el.textContent?.trim().startsWith(label),
  )
  if (!button) throw new Error(`no button ${label}`)
  await act(async () => button.click())
}

// Prevents: a phone that shows the permissions only inside the "+" sheet.
it.each([false, true])(
  'shows the mode beside the field, one-row layout %s',
  async (compact) => {
    await render({ compact })
    await open()
    expect(shown()).toBe('Permissions: Manual')
    await render({ compact, permissionMode: 'full' })
    expect(shown()).toBe('Permissions: Full')
  },
)

// Prevents: two modes that look alike, and a lock, which says in this composer
// that a choice is fixed.
it('has a shield of its own for each mode, and one while it is loading', async () => {
  const icon = async (props: Partial<ComponentProps<typeof Composer>>) => {
    await render(props)
    await open()
    return document
      .querySelector('[data-permission-button] svg')
      ?.getAttribute('data-iii-icon')
  }
  expect(await icon({ permissionMode: 'manual' })).toBe('shield')
  expect(await icon({ permissionMode: 'auto' })).toBe('shield-check')
  expect(await icon({ permissionMode: 'full' })).toBe('shield-off')
  expect(await icon({ permissionModeLoading: true })).toBe('shield-question')
})

// Prevents: a "+" sheet that says Manual beside the icon of Auto.
it('has the same icon in the "+" sheet', async () => {
  const icon = async (props: Partial<ComponentProps<typeof Composer>>) => {
    await render(props)
    const row = [...document.querySelectorAll('button')].find((button) =>
      button.textContent?.startsWith('Permissions'),
    )
    return row?.querySelector('svg')?.getAttribute('data-iii-icon')
  }
  await render()
  await press('attach files, model and settings')
  expect(await icon({ permissionMode: 'manual' })).toBe('shield')
  expect(await icon({ permissionMode: 'full' })).toBe('shield-off')
  expect(await icon({ permissionModeLoading: true })).toBe('shield-question')
})

it('folded, it shows the mode only when that lets more through', async () => {
  await render()
  expect(shown()).toBeNull()
  await render({ permissionMode: 'auto' })
  expect(shown()).toBe('Permissions: Auto')
  await render({ permissionMode: 'full' })
  expect(shown()).toBe('Permissions: Full')
})

it('opens on the choice, and is done once it is made', async () => {
  await render()
  await open()
  await press('Permissions: Manual')
  expect(document.body.textContent).toContain(
    'Control when functions require your approval.',
  )
  await press('Auto')
  expect(pick).toHaveBeenCalledExactlyOnceWith('auto')
  expect(sheetIsOpen()).toBe(false)
})

it('is done with the mode that holds already, too', async () => {
  await render()
  await open()
  await press('Permissions: Manual')
  await act(async () =>
    document
      .querySelector<HTMLInputElement>('input[type="radio"]:checked')
      ?.click(),
  )
  expect(pick).not.toHaveBeenCalled()
  expect(sheetIsOpen()).toBe(false)
})

it('says that the mode is loading instead of guessing it', async () => {
  await render({ permissionModeLoading: true })
  await open()
  expect(shown()).toBe('Permissions: loading')
  await press('Permissions: loading')
  const choices = [
    ...document.querySelectorAll<HTMLInputElement>('input[type="radio"]'),
  ]
  expect(choices.map((choice) => choice.value)).toEqual([
    'manual',
    'auto',
    'full',
  ])
  expect(choices.some((choice) => choice.checked)).toBe(false)
})

// Prevents: a tap that closes the keyboard over a message being written.
it('leaves the caret in the message', async () => {
  await render({ compact: true })
  const down = new MouseEvent('mousedown', {
    bubbles: true,
    cancelable: true,
  })
  document.querySelector('[data-permission-button]')?.dispatchEvent(down)
  expect(down.defaultPrevented).toBe(true)
})

it("names Claude Code's mode, and explains it in the sheet", async () => {
  const note = claudeCodePermissions('bypassPermissions', null)
  await render({ showPermissionMode: true, permissionNote: note })
  expect(shown()).toBe('Permissions: Skips prompts')
  await press('Permissions: Skips prompts')
  expect(document.body.textContent).toContain(note.description)
})

it('shows none where there is nothing to say', async () => {
  await render({ showPermissionMode: false })
  expect(shown()).toBeNull()
})
