import type { Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ProfileOption } from './model'
import { createProfileOptionsControl, ProfileOptionsMenu } from './profile-options'

const handlers = vi.hoisted(() => [] as Array<(value: string) => void>)

// The real package throws when loaded directly; each menu part is a plain element here.
vi.mock('@iii-dev/console-ui', () => ({
  DropdownMenu: ({ children }: { children?: ReactNode }) => <>{children}</>,
  DropdownMenuTrigger: (props: Record<string, unknown>) => <button type="button" {...props} />,
  DropdownMenuContent: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  DropdownMenuLabel: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  DropdownMenuSeparator: () => <hr />,
  DropdownMenuRadioGroup: ({
    value,
    onValueChange,
    children,
  }: {
    value: string
    onValueChange: (value: string) => void
    children?: ReactNode
  }) => {
    handlers.push(onValueChange)
    return <div data-value={value}>{children}</div>
  },
  DropdownMenuRadioItem: ({ value, children }: { value: string; children?: ReactNode }) => (
    <div data-item={value}>{children}</div>
  ),
}))

const WORKFLOW: ProfileOption[] = [
  {
    key: 'approve',
    label: 'Approvals',
    default_help: 'Asks only what matters',
    choices: [{ value: 'on', label: 'Ask at each step', help: 'Design, Plan and Finish cards' }],
  },
  {
    key: 'finish',
    label: 'Finish',
    choices: [
      { value: 'pr', label: 'Open a PR' },
      { value: 'keep', label: 'Keep the branch' },
    ],
  },
  { key: 'budget_tokens', label: 'Budget', choices: [{ value: '', label: 'No limit' }] },
]

const profile = { id: 'workflow', name: 'Workflow', icon: 'code', color: 'green' }

function menu(picks: Record<string, string>, extra: { options?: ProfileOption[]; disabled?: boolean } = {}) {
  const onPick = vi.fn()
  const html = renderToStaticMarkup(
    <ProfileOptionsMenu
      profile={profile}
      options={extra.options ?? WORKFLOW}
      picks={picks}
      disabled={extra.disabled ?? false}
      onPick={onPick}
    />,
  )
  return { html, onPick }
}

const groupValues = (html: string) => [...html.matchAll(/data-value="([^"]*)"/g)].map((m) => m[1])

describe('ProfileOptionsMenu', () => {
  beforeEach(() => {
    handlers.length = 0
  })

  it('renders nothing for a profile without options', () => {
    expect(menu({}, { options: [] }).html).toBe('')
  })

  it('is a gear with the count set, named for the profile', () => {
    const { html } = menu({ approve: 'on' })
    expect(html).toContain('data-iii-icon="settings"')
    expect(html).toContain('<span class="dir-ui-po-count">1</span>')
    expect(html).toContain('aria-label="Run settings for Workflow, 1 set"')
    expect(html).not.toContain('>Workflow<')
    expect(menu({}).html).toContain('aria-label="Run settings for Workflow"')
    expect(menu({}).html).not.toContain('dir-ui-po-count')
  })

  it('lists Default and every choice with its help', () => {
    const { html } = menu({})
    expect(html).toContain('data-item="#default"')
    expect(html).toContain('>Default<')
    expect(html).toContain('>Ask at each step<')
    expect(html).toContain('>Design, Plan and Finish cards<')
    expect(html).toContain('data-item=""')
    expect(html).toContain('Applies when your next message starts a goal. A run already going keeps its settings.')
  })

  it('Default shows what the profile does by default, when it says', () => {
    const { html } = menu({})
    expect(html).toContain(
      '<div data-item="#default">Default<span class="dir-ui-po-help">Asks only what matters</span></div>',
    )
    expect(html.match(/data-item="#default">Default<\/div>/g)).toHaveLength(2)
  })

  it('marks the current pick, Default when unset', () => {
    expect(groupValues(menu({ approve: 'on' }).html)).toEqual(['on', '#default', '#default'])
  })

  it('Default clears, a choice sets', () => {
    const { onPick } = menu({ approve: 'on', finish: 'pr' })
    handlers[1]('#default')
    expect(onPick).toHaveBeenLastCalledWith('finish', null)
    handlers[1]('keep')
    expect(onPick).toHaveBeenLastCalledWith('finish', 'keep')
    handlers[2]('')
    expect(onPick).toHaveBeenLastCalledWith('budget_tokens', '')
    expect(onPick).toHaveBeenCalledTimes(3)
  })

  it('re-picking the current row writes nothing', () => {
    const { onPick } = menu({ approve: 'on' })
    handlers[0]('on')
    handlers[1]('#default')
    handlers[2]('#default')
    expect(onPick).not.toHaveBeenCalled()
  })

  it('the No limit choice shows as picked', () => {
    const { html, onPick } = menu({ budget_tokens: '' })
    expect(groupValues(html)[2]).toBe('')
    handlers[2]('#default')
    expect(onPick).toHaveBeenCalledWith('budget_tokens', null)
  })

  it('is disabled while locked', () => {
    expect(menu({}, { disabled: true }).html).toContain('disabled=""')
  })
})

describe('createProfileOptionsControl', () => {
  it('the control renders nothing until its options are read', () => {
    const Control = createProfileOptionsControl({ iii: { call: vi.fn() } } as unknown as Host)
    const html = renderToStaticMarkup(
      <Control
        sessionId="s1"
        isStreaming={false}
        metadata={{}}
        setMetadata={vi.fn()}
        agentProfile={{ id: 'workflow' }}
      />,
    )
    expect(html).toBe('')
  })
})
