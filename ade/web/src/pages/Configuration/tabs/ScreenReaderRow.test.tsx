// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { saveScreenReaderLevel } from '@/lib/screen-reader-level'
import {
  GENERAL_ANCHOR,
  generalSearchFields,
} from '../lib/general-settings-index'
import { ScreenReaderRow } from './ScreenReaderRow'

it('shows the level in use, where settings search looks for it', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  await act(async () => root.render(<ScreenReaderRow />))
  expect(host.textContent).toContain('Says when an agent starts')
  await act(async () => saveScreenReaderLevel('everything'))
  expect(host.textContent).toContain('each step it takes')
  expect(host.querySelector(`#${GENERAL_ANCHOR.screenReader}`)).not.toBeNull()
  expect(generalSearchFields(false).map((field) => field.anchor)).toContain(
    GENERAL_ANCHOR.screenReader,
  )
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
