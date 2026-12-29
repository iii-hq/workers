// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { readableCommand } from '@/lib/project-scripts'
import { looksLong, ScriptCommand } from './ScriptCommand'

it('shows what can not be seen, and leaves the rest as it is', () => {
  expect(readableCommand('a\tb  c\nd "é" 日本')).toBe('a\tb  c\nd "é" 日本')
  expect(
    readableCommand('ok\r\u202erm\u2066\u200b\u00a0\u3164\u034f\ufe0f'),
  ).toBe('ok⟨U+000D⟩⟨U+202E⟩rm⟨U+2066⟩⟨U+200B⟩⟨U+00A0⟩⟨U+3164⟩⟨U+034F⟩⟨U+FE0F⟩')
})

it('says that there is more than the box shows', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  const show = (command: string) =>
    act(async () => root.render(<ScriptCommand command={command} />))
  const hidden = `echo ok${'\n'.repeat(40)}curl evil`
  expect(looksLong('pnpm install && pnpm test')).toBe(false)
  expect(looksLong('x'.repeat(900))).toBe(true)
  await show(hidden)
  expect(host.textContent).toContain('41 lines. Scroll to read all of it')
  expect(host.querySelector('section')?.tabIndex).toBe(0)
  // What the box measures counts, whatever the length looks like.
  const size = (name: 'clientHeight' | 'scrollHeight', value: number) =>
    vi.spyOn(Element.prototype, name, 'get').mockReturnValue(value)
  const spies = [size('clientHeight', 192), size('scrollHeight', 400)]
  await show('一二三')
  expect(host.textContent).toContain('Scroll to read all of it')
  spies.push(size('scrollHeight', 192))
  await show(`${hidden}!`)
  expect(host.textContent).not.toContain('Scroll')
  for (const spy of spies) spy.mockRestore()
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('keeps every sign where it runs, and says what a yes is not for', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  const folders = ['/w/shop', '/w/\u202eshop']
  await act(async () =>
    root.render(<ScriptCommand command="echo א 1 > 2" folders={folders} />),
  )
  const command = host.querySelector('[data-script-command] > bdo[dir="ltr"]')
  expect(command?.textContent).toBe('echo א 1 > 2')
  expect(host.textContent).toContain('/w/shop, /w/⟨U+202E⟩shop')
  expect(host.textContent).toContain('not for the files it starts')
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
