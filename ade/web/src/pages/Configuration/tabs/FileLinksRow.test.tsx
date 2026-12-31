// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { loadFileLinkTarget } from '@/lib/file-link-target'
import {
  GENERAL_ANCHOR,
  generalSearchFields,
} from '../lib/general-settings-index'
import {
  buildSettingsSearchIndex,
  searchSettings,
} from '../lib/settings-search'
import { FileLinksRow } from './FileLinksRow'

const select = vi.hoisted(() => ({
  value: '',
  pick: (_value: string) => {},
}))
vi.mock('@/components/shadcn/select', () => ({
  Select: ({
    value,
    onValueChange,
  }: {
    value: string
    onValueChange: (value: string) => void
  }) => {
    select.value = value
    select.pick = onValueChange
    return null
  },
  SelectTrigger: () => null,
  SelectValue: () => null,
  SelectContent: () => null,
  SelectItem: () => null,
}))

it('stores the choice and shows it again', ({ onTestFinished }) => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  const host = document.createElement('div')
  let root = createRoot(host)
  onTestFinished(() => {
    act(() => root.unmount())
    localStorage.clear()
    vi.unstubAllGlobals()
  })
  const show = () =>
    act(() =>
      root.render(
        <ul>
          <FileLinksRow />
        </ul>,
      ),
    )
  show()
  expect(select.value).toBe('panel')
  act(() => select.pick('window'))
  expect(select.value).toBe('window')
  expect(loadFileLinkTarget()).toBe('window')

  act(() => root.unmount())
  root = createRoot(host)
  show()
  expect(select.value).toBe('window')
})

it('is found by the settings search', () => {
  const results = searchSettings(
    buildSettingsSearchIndex([
      {
        id: 'general',
        name: 'General',
        aliases: [],
        description: '',
        fields: generalSearchFields(false),
      },
    ]),
    'file links',
  )
  expect(JSON.stringify(results)).toContain(GENERAL_ANCHOR.fileLinks)
})
