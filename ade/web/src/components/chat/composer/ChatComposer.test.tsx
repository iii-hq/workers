// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { ChatComposer } from './ChatComposer'
import type { ComposerHost } from './host'

vi.mock('../Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./lexical-props', () => ({ lexicalComposerProps: () => ({}) }))
vi.mock('./tiptap/RichComposer', () => {
  throw new Error('gone with the last release')
})

it('falls back to the usual composer when the rich one is gone, and says so', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  await act(async () =>
    root.render(<ChatComposer host={{} as ComposerHost} choice="rich" />),
  )
  await vi.waitFor(() => expect(host.querySelector('textarea')).not.toBeNull())
  expect(host.querySelector('[role="status"]')?.textContent).toContain(
    'could not be loaded',
  )
  expect(logged.mock.calls.flat().join()).toContain('did not load')
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
