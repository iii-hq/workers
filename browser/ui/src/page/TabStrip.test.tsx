import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { BrowserSessionInfo } from '../lib/browser'
import { TabStrip } from './TabStrip'

vi.mock('@iii-dev/console-ui', () => ({
  IconButton: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
}))

const tab: BrowserSessionInfo = {
  session_id: 'b1',
  url: 'https://example.com/',
  title: 'Example',
  headless: true,
  created_ms: 0,
  last_used_ms: 0,
  console_entries: 0,
}

const strip = (favicon: string) =>
  renderToStaticMarkup(
    <TabStrip
      tabs={[{ ...tab, favicon }]}
      selectedId="b1"
      starting={false}
      onSelect={() => {}}
      onClose={() => {}}
      onNew={() => {}}
    />,
  )

describe('a tab’s icon', () => {
  it('shows an icon the worker read', () => {
    expect(strip('data:image/png;base64,AAAA')).toContain('src="data:image/png;base64,AAAA"')
  })

  it.each([
    'https://icon.invalid/favicon.png',
    'http://icon.invalid/favicon.png',
    '//icon.invalid/favicon.png',
    '/favicon.png',
  ])('loads nothing for an address: %s', (address) => {
    const html = strip(address)
    expect(html).not.toContain('<img')
    expect(html).not.toContain('icon.invalid')
    expect(html).toContain('<svg')
  })
})
