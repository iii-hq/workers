// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { validateWorkspaceDir } from '@/lib/working-dir'
import { DirectoryPicker } from './DirectoryPicker'

const folder = (name: string, last_used_at: number) => ({
  path: `/work/${name}`,
  name,
  last_used_at,
})

vi.mock('@/lib/backend/folders', () => ({
  listSavedFolders: vi.fn(async () => [folder('shop', 3), folder('site', 2)]),
  upsertSavedFolder: vi.fn(async (path: string) => ({
    path,
    name: path.split('/').at(-1),
    last_used_at: 9,
  })),
  deleteSavedFolder: vi.fn(),
}))
vi.mock('@/lib/working-dir', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  validateWorkspaceDir: vi.fn(async (path: string) => ({ ok: true, path })),
}))

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let host: HTMLElement
let root: Root
const onChange = vi.fn()

beforeEach(async () => {
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  onChange.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <DirectoryPicker
          presentation="embedded"
          value={null}
          onChange={onChange}
          noProject={{ selected: false, onSelect: () => {} }}
        />
      </TooltipProvider>,
    ),
  )
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const field = () => host.querySelector<HTMLInputElement>('input')
const focused = () => document.activeElement?.textContent
const press = (key: string, more: KeyboardEventInit = {}) =>
  act(async () => {
    document.activeElement?.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, ...more }),
    )
  })
const type = (value: string) =>
  act(async () => {
    const input = field()
    if (!input) throw new Error('no search field')
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
    input.focus()
  })

it('walks through the rows with the arrows, and back to the field', async () => {
  field()?.focus()
  await press('ArrowUp')
  expect(document.activeElement).toBe(field())
  const met: (string | null | undefined)[] = []
  for (let i = 0; i < 5; i++) {
    await press('ArrowDown')
    met.push(focused())
  }
  // It stays on the last one.
  expect(met).toEqual([
    'No project',
    'shop',
    'site',
    expect.stringContaining('Add folder'),
    expect.stringContaining('Add folder'),
  ])
  for (let i = 0; i < 4; i++) await press('ArrowUp')
  expect(document.activeElement).toBe(field())
})

it('goes on writing in the field from a row', async () => {
  field()?.focus()
  await press('ArrowDown')
  await press('n', { metaKey: true })
  expect(focused()).toBe('No project')
  await press('s')
  expect(document.activeElement).toBe(field())
})

it('leaves the Enter that ends an input method alone', async () => {
  await type('sit')
  await press('Enter', { isComposing: true })
  await press('Enter', { keyCode: 229 })
  expect(onChange).not.toHaveBeenCalled()
})

it('reaches a pasted path first, and stays usable when it is refused', async () => {
  vi.mocked(validateWorkspaceDir).mockResolvedValueOnce({
    ok: false,
    error: 'gone',
  })
  await type('/work/gone')
  await press('ArrowDown')
  expect(focused()).toContain('Use /work/gone')
  await act(async () => (document.activeElement as HTMLElement).click())
  expect(host.textContent).toContain("can't use /work/gone")
  expect(document.activeElement).toBe(field())
  expect(onChange).not.toHaveBeenCalled()
})

it('takes the first match with Enter, and nothing without a query', async () => {
  field()?.focus()
  await press('Enter')
  expect(onChange).not.toHaveBeenCalled()
  await type('sit')
  await press('Enter')
  expect(onChange).toHaveBeenCalledWith('/work/site')
})
