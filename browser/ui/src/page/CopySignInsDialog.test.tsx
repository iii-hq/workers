import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { BrowserProfile } from '../lib/profiles'
import {
  type ArrivedSite,
  clock,
  endedSentence,
  isAtItsOwnAddress,
  leftBehind,
  loadedSentences,
  replaced,
  PROGRAM_RELEASED,
  type SignInsStatus,
  signInsStatus,
  waysToCopySignIns,
} from '../lib/sign-ins'
import { Arrived, CopySignInsDialog, Waiting } from './CopySignInsDialog'
import { PageMenu } from './PageMenu'

// Named by a variable, because this package has no Node types.
const fs: { readFileSync(path: URL, encoding: 'utf8'): string } = await import('node:fs' as string)

vi.mock('@iii-dev/console-ui', () => {
  const Pass = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    Button: ({ children, disabled }: { children?: ReactNode; disabled?: boolean }) => (
      <button type="button" disabled={disabled}>
        {children}
      </button>
    ),
    Dialog: Pass,
    DropdownMenu: Pass,
    DropdownMenuContent: Pass,
    DropdownMenuItem: Pass,
    DropdownMenuSeparator: () => <hr />,
    DropdownMenuTrigger: Pass,
    DialogContent: Pass,
    DialogDescription: Pass,
    DialogTitle: Pass,
    Select: ({ value, options }: { value: string; options: { value: string; label: string }[] }) => (
      <select value={value} disabled>
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    ),
    StatusPanel: ({ headline, detail }: { headline: ReactNode; detail?: ReactNode }) => (
      <p>
        {headline} {detail}
      </p>
    ),
  }
})

const site = (over: Partial<ArrivedSite> = {}): ArrivedSite => ({
  site: 'example.com',
  cookies: 3,
  replaces: 0,
  left_out: {},
  other_hosts: [],
  ...over,
})
const status = (over: Partial<SignInsStatus> = {}): SignInsStatus => ({
  step: 'arrived',
  seconds: 600,
  words: 'one two three four',
  sites: [site()],
  replaces_known: true,
  ...over,
})
const profiles: BrowserProfile[] = [
  { id: 'default', name: 'Default', default: true, agents: true, tabs: 1 },
  { id: 'a1', name: 'Work', default: false, agents: false, tabs: 0 },
]
const drawn = (list: BrowserProfile[]) =>
  renderToStaticMarkup(
    <CopySignInsDialog
      iii={{ call: vi.fn() } as never}
      profiles={list}
      address="https://iii.example.com"
      onProfiles={() => {}}
      onClose={() => {}}
    />,
  )

describe('copying sign-ins from another browser', () => {
  /** The program tells the person to choose it by this name. */
  it('is called the same in the menu, in its title and by the program', () => {
    const name = 'Copy sign-ins from another browser'
    const menu = (can: boolean) =>
      renderToStaticMarkup(
        <PageMenu actions={{} as never} zoom={100} devtoolsOpen={false} canSendToChat canCopySignIns={can} />,
      )
    expect(menu(true)).toContain(`${name}…`)
    expect(menu(false)).not.toContain(name)
    expect(drawn(profiles)).toContain(`<div>${name}</div>`)
    const words = fs.readFileSync(
      new URL('../../../../crates/browser-sign-ins/src/front/words.rs', import.meta.url),
      'utf8',
    )
    expect(words.replace(/\s+/g, ' ')).toContain(`choose \\"${name}\\"`)
  })

  it('is offered nowhere before there is a release of the program', () => {
    const { menu, commands } = waysToCopySignIns(true, () => {}, false)
    expect(menu).toBeUndefined()
    expect(commands).toEqual([])
    // The page asks without saying: then the constant decides.
    const offered = waysToCopySignIns(true, () => {})
    expect(offered.menu !== undefined).toBe(PROGRAM_RELEASED)
    expect(offered.commands.length > 0).toBe(PROGRAM_RELEASED)
  })

  it('is offered only where the page shows the iii at its own address', () => {
    const at = 'https://iii.example.com'
    expect(isAtItsOwnAddress(`${at}/ui/browser/page.js?v=1`, at)).toBe(true)
    // What the console reads for an engine saved in its switcher.
    for (const page of [
      `blob:${at}/0a1b2c3d`,
      `${at}/cloud/teams/a/computers/b/console/ui/browser/page.js`,
      'https://iii.example.com.example.net/ui/browser/page.js',
    ]) {
      expect(isAtItsOwnAddress(page, at)).toBe(false)
    }
  })

  it('is offered in the menu and the palette once there is one', () => {
    const open = vi.fn()
    const { menu, commands } = waysToCopySignIns(true, open, true)
    menu?.()
    commands[0]?.run()
    expect(open).toHaveBeenCalledTimes(2)
    expect(commands.map((command) => [command.title, command.enabled()])).toEqual([
      ['Copy sign-ins from another browser', true],
    ])
    // A worker without profiles has nowhere to copy them into.
    const without = waysToCopySignIns(false, open, true)
    expect([without.menu, without.commands[0]?.enabled()]).toEqual([undefined, false])
  })

  it('offers only profiles agents cannot use, or a new one', () => {
    const html = drawn(profiles)
    expect(html).toContain('<option value="a1" selected="">Work</option>')
    expect(html).toContain('A new profile')
    expect(html).not.toContain('Default')
    expect(drawn(profiles.slice(0, 1))).toContain('<option value="new" selected="">')
  })

  it('shows the code with the address and the warning beside it', () => {
    const html = renderToStaticMarkup(
      <Waiting code="iii-sign-ins-1.made-up" address="https://iii.example.com" seconds={245} />,
    )
    expect(html).toContain('aria-label="The code for the program">iii-sign-ins-1.made-up</code>')
    expect(html).toContain('https://iii.example.com')
    expect(html).toContain('Only use this code if you opened this page yourself.')
    expect(html).toContain('4:05')
  })

  it('shows the words, the counts, what is replaced and what stayed behind', () => {
    const html = renderToStaticMarkup(
      <Arrived
        status={status({
          sites: [
            site({
              replaces: 2,
              left_out: { expired: 1, other_host: 4 },
              other_hosts: ['mail.example.com', 'a.example.com'],
            }),
          ],
        })}
      />,
    )
    expect(html).toContain('one two three four')
    expect(html).toContain('3 cookies')
    expect(html).toContain('Replaces 2 cookies this profile has for it.')
    expect(html).toContain('4 for hosts the code doesn&#x27;t name (mail.example.com, a.example.com)')
  })

  it('says when it is not known what the profile has', () => {
    const with_ = (known?: boolean) =>
      renderToStaticMarkup(<Arrived status={status({ replaces_known: known })} />)
    expect(with_()).toContain('Looking at what the profile already has')
    expect(with_(false)).toContain('looked at. What it has for these sites is replaced.')
    expect(with_(true)).not.toMatch(/Looking|looked at/)
  })

  it('reads what the worker says, and nothing it does not know', async () => {
    const call = async () => ({ step: 'over', ended: 'time_over', seconds: 0, sites: [] })
    const read = await signInsStatus({ call } as never, 't')
    expect(read.ended && endedSentence(read.ended)).toBe('The time ran out. Nothing was loaded.')
  })

  it('has a sentence for each part', () => {
    expect(clock(5)).toBe('0:05')
    expect(leftBehind(site())).toBeNull()
    expect(replaced(site())).toBeNull()
    expect(leftBehind(site({ left_out: { later: 1 } }))).toBe('Stayed there: 1 for another reason.')
  })

  it('says what became of the sites', () => {
    const site = (name: string, refused = 0) => ({ site: name, loaded: 2, refused })
    expect(
      loadedSentences({ profile: 'Work', sites: [site('a.test')], browser_ended: false, not_begun: [] }),
    ).toMatchObject({ variant: 'success', headline: 'Loaded 1 site into "Work".' })
    expect(
      loadedSentences({
        profile: 'Work',
        sites: [site('a.test', 1), site('b.test')],
        browser_ended: false,
        not_begun: [],
      }),
    ).toEqual({
      variant: 'warn',
      headline: 'Loaded 2 sites into "Work".',
      detail: 'Refused by the browser: 1 cookie of a.test.',
    })
    // The one that is mixed is named, with what to do about it.
    const brokeOff = {
      profile: 'Work',
      sites: [site('a.test')],
      broke_off_at: 'b.test',
      browser_ended: false,
      not_begun: ['c.test'],
    }
    const mixed = 'That site may have some of the old cookies and some of the new ones.'
    expect(loadedSentences(brokeOff)).toEqual({
      variant: 'alert',
      headline: 'Loading broke off at b.test. Sign in there again in "Work".',
      detail: `${mixed} Loaded: a.test. As before: c.test.`,
    })
    // It may have taken those before with it.
    expect(loadedSentences({ ...brokeOff, browser_ended: true }).detail).toBe(
      `${mixed} Chromium itself ended there, so check these too: a.test. As before: c.test.`,
    )
  })
})
