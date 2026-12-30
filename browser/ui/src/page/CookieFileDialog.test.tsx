import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { cookieSites } from '../lib/cookie-sites'
import { CookieFileDialog, loadSentence } from './CookieFileDialog'

vi.mock('@iii-dev/console-ui', () => {
  const Pass = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    Button: ({ children, disabled }: { children?: ReactNode; disabled?: boolean }) => (
      <button type="button" disabled={disabled}>
        {children}
      </button>
    ),
    Checkbox: ({ label, checked }: { label?: ReactNode; checked?: boolean }) => (
      <label>
        <input type="checkbox" readOnly checked={checked} />
        {label}
      </label>
    ),
    Dialog: Pass,
    DialogContent: Pass,
    DialogDescription: Pass,
    DialogTitle: Pass,
    SearchField: () => <input type="search" />,
    StatusPanel: ({ headline }: { headline: string }) => <p>{headline}</p>,
  }
})

const cookies = (hosts: string[]) => hosts.map((domain) => ({ name: 'sid', value: 'made-up', domain }))
const drawn = (hosts: string[]) =>
  renderToStaticMarkup(
    <CookieFileDialog
      file={cookieSites(cookies(hosts), 0)}
      incognito={false}
      onLoad={async () => {}}
      onClose={() => {}}
    />,
  )

describe('the sites of a cookie file, to pick from', () => {
  it('shows each site with its count, none picked, and nothing to load yet', () => {
    const html = drawn(['.a.test', 'www.a.test', 'b.test'])
    expect(html).toContain('a.test</span>')
    expect(html).toContain('2 cookies')
    expect(html).toContain('1 cookie<')
    expect(html).not.toContain('checked')
    expect(html).toContain('<button type="button" disabled="">Load</button>')
  })

  it('shows no name and no value of a cookie', () => {
    expect(drawn(['a.test'])).not.toMatch(/sid|made-up/)
  })

  it('has a search field only for a long list', () => {
    expect(drawn(['a.test', 'b.test'])).not.toContain('type="search"')
    expect(drawn([...'abcdefgh'].map((c) => `${c}.test`))).toContain('type="search"')
  })

  it('says that agents are signed in too, and where the cookies go', () => {
    expect(loadSentence(3, false)).toBe(
      'The sign-ins for these 3 sites are loaded into this browser. Agents that use it are signed in there too.',
    )
    expect(loadSentence(1, true)).toContain('this incognito tab')
  })
})
