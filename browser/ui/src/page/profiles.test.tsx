import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { BrowserSessionInfo } from '../lib/browser'
import type { BrowserProfile } from '../lib/profiles'
import { nameKey, ProfilesDialog, recordingsNote, removalWarning } from './ProfilesDialog'
import { TabStrip } from './TabStrip'

vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    Button: ({ children, disabled }: { children?: ReactNode; disabled?: boolean }) => (
      <button type="button" disabled={disabled}>
        {children}
      </button>
    ),
    ConfirmDialog: () => null,
    Dialog: Plain,
    DialogContent: Plain,
    DialogDescription: Plain,
    DialogTitle: Plain,
    DropdownMenu: Plain,
    DropdownMenuContent: Plain,
    DropdownMenuItem: ({ children }: { children?: ReactNode }) => (
      <div role="menuitem">{children}</div>
    ),
    DropdownMenuSeparator: () => <hr />,
    DropdownMenuTrigger: Plain,
    IconButton: ({ label }: { label: string }) => <button type="button" aria-label={label} />,
    Input: ({ value, 'aria-label': label }: { value: string; 'aria-label'?: string }) => (
      <input value={value} aria-label={label} readOnly />
    ),
    Switch: ({ checked, 'aria-label': label }: { checked?: boolean; 'aria-label'?: string }) => (
      <input type="checkbox" checked={checked} aria-label={label} readOnly />
    ),
  }
})

const tab: BrowserSessionInfo = {
  session_id: 'b1',
  url: 'https://example.com/',
  title: 'Example',
  headless: true,
  created_ms: 0,
  last_used_ms: 0,
  console_entries: 0,
}

const profiles: BrowserProfile[] = [
  { id: 'default', name: 'Default', default: true, agents: true, tabs: 1 },
  { id: 'a1', name: 'Work', default: false, agents: false, tabs: 0 },
]

const strip = (shown: BrowserSessionInfo, withProfiles: boolean) =>
  renderToStaticMarkup(
    <TabStrip
      tabs={[shown]}
      selectedId="b1"
      starting={false}
      onSelect={() => {}}
      onClose={() => {}}
      onNew={() => {}}
      profileMenu={
        withProfiles
          ? { profiles, onOpenIn: () => {}, onManage: () => {}, onOpened: () => {} }
          : null
      }
    />,
  )

describe('profiles in the tab strip', () => {
  it('names the profile on a tab that is not in the default one', () => {
    const html = strip({ ...tab, profile: { id: 'a1', name: 'Work' } }, false)
    expect(html).toContain('>Work</span>')
    expect(html).toContain('Profile: Work')
    expect(strip(tab, false)).not.toContain('br-ui-tab-profile')
  })

  it('offers every profile and the way to manage them', () => {
    const html = strip(tab, true)
    for (const words of ['new tab in a profile', 'Default', 'Work', 'Manage profiles…']) {
      expect(html).toContain(words)
    }
  })

  it('shows no arrow with a worker that has no profiles', () => {
    expect(strip(tab, false)).not.toContain('new tab in a profile')
  })

  it('says why a tab sleeps that nobody left alone', () => {
    const asleep = { ...tab, active: false }
    expect(strip({ ...asleep, asleep_because: 'crashed' }, false)).toContain('Chromium crashed')
    expect(strip({ ...asleep, asleep_because: 'make_room' }, false)).toContain('to make room')
    expect(strip(asleep, false)).toContain('Asleep — select')
  })
})

describe('managing profiles', () => {
  const dialog = (list: Partial<Parameters<typeof ProfilesDialog>[0]['list']> = {}) =>
    renderToStaticMarkup(
      <ProfilesDialog
        iii={{} as never}
        open
        onOpenChange={() => {}}
        list={{ profiles, limit: 24, ...list }}
        onChanged={() => {}}
      />,
    )

  it('renames and removes only the person’s own, and says who may use each', () => {
    const html = dialog()
    expect(html).toContain('aria-label="Rename Work"')
    expect(html).not.toContain('aria-label="Rename Default"')
    expect(html.match(/Remove profile and data…/g)).toHaveLength(1)
    expect(html.match(/Clear data…/g)).toHaveLength(2)
    const agentsSwitch = (name: string) =>
      html.match(new RegExp(`<input[^>]*aria-label="Agents may use ${name}"[^>]*>`))?.[0]
    expect(agentsSwitch('Default')).toContain('checked=""')
    expect(agentsSwitch('Work')).toBeDefined()
    expect(agentsSwitch('Work')).not.toContain('checked=""')
  })

  it('adds none past the limit, nor to a list that cannot be read', () => {
    expect(dialog()).not.toContain('disabled=""')
    expect(dialog({ limit: 1 })).toContain('disabled=""')
    const unreadable = dialog({ error: 'the list cannot be read' })
    expect(unreadable).toContain('the list cannot be read')
    expect(unreadable).toContain('disabled=""')
  })

  it('saves a name on Enter, but not on the one that ends a composition', () => {
    expect(nameKey('Enter', false)).toBe('save')
    expect(nameKey('Enter', true)).toBeNull()
    expect(nameKey('Escape', false)).toBe('discard')
    expect(nameKey('Escape', true)).toBeNull()
    expect(nameKey('a', false)).toBeNull()
  })

  it('says when closing a profile to agents stopped recordings', () => {
    expect(recordingsNote('Work', 0)).toBeNull()
    expect(recordingsNote('Work', 1)).toBe(
      'A recording in "Work" stopped: an agent may have started it.',
    )
    expect(recordingsNote('Work', 2)).toContain('2 recordings in "Work" stopped')
  })

  it('names the open tabs before it removes a profile', () => {
    const open = (n: number) =>
      Array.from({ length: n }, (_, i) => ({ session_id: `b${i}`, url: `https://${i}.test/` }))
    expect(removalWarning([])).toContain('No tab is open')
    expect(removalWarning([{ ...open(1)[0], title: 'Mail' }])).toContain('This tab closes: Mail.')
    expect(removalWarning(open(7))).toContain('https://4.test/ and 2 more.')
  })
})
