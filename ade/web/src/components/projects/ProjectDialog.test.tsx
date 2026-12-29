// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import { seedClaudeAccountsForTests } from '@/lib/backend/claude-accounts'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import {
  allowScripts,
  forgetAllowedHereForTests,
  isAllowed,
  type ProjectScript,
} from '@/lib/project-scripts'
import { usageFixture } from '@/stories/fixtures/claude-accounts-fixtures'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// The engine's folder picker is its own suite; here it hands back one path.
vi.mock('@/components/chat/DirectoryPicker', () => ({
  DirectoryPicker: ({
    onChange,
    emptyLabel,
  }: {
    onChange: (dir: string) => void
    emptyLabel: string
  }) => (
    <button type="button" onClick={() => onChange(pickNext.path)}>
      {emptyLabel}
    </button>
  ),
}))
const pickNext = { path: '/home/u/work/acme/api' }
// No engine here: every call fails, so the seeded stores stand. The calls
// are kept, to read the request a save sends.
const engine = vi.hoisted(() => ({ calls: [] as [string, unknown][] }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (fn: string, payload?: unknown) => {
      engine.calls.push([fn, payload])
      throw new Error('no engine in tests')
    },
  }),
}))

import { ProjectDialog, saveProject } from './ProjectDialog'

const billing: ChatProject = {
  id: 'prj_billing',
  name: 'billing-api',
  color: 'blue',
  folders: ['/home/u/work/billing'],
  created_at_ms: 0,
  updated_at_ms: 0,
}

const conversations = [
  { id: 'a', workingDir: '/home/u/work/acme/web', projectId: undefined },
  { id: 'b', workingDir: '/home/u/work/acme/web/src', projectId: 'none' },
  { id: 'c', workingDir: '/home/u/work/acme/api' },
  { id: 'd', workingDir: '/home/u/work/acme/web', projectId: 'prj_other' },
  { id: 'child', workingDir: '/home/u/work/acme/web', parentId: 'a' },
]

let root: Root | null = null
let host: HTMLElement | null = null

function render(props: Partial<Parameters<typeof ProjectDialog>[0]> = {}) {
  const save = vi.fn(async (input: { name: string }) => ({
    project: { ...billing, id: 'prj_new', name: input.name },
    moved: 3,
  }))
  const onSaved = vi.fn()
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => {
    root?.render(
      <TooltipProvider delay={0}>
        <ProjectDialog
          open
          onOpenChange={vi.fn()}
          projects={[billing]}
          conversations={conversations}
          initialFolders={['/home/u/work/acme/web/']}
          save={save as never}
          onSaved={onSaved}
          {...props}
        />
      </TooltipProvider>,
    )
  })
  return { save, onSaved }
}

const dialog = () =>
  document.body.querySelector('[role="dialog"]') as HTMLElement
const button = (text: string) =>
  [...dialog().querySelectorAll('button')].find(
    (b) =>
      b.textContent?.trim() === text || b.getAttribute('aria-label') === text,
  ) as HTMLButtonElement | undefined
const nameInput = () =>
  dialog().querySelector('input[name="project-name"]') as HTMLInputElement

function typeName(value: string) {
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  act(() => {
    setter?.call(nameInput(), value)
    nameInput().dispatchEvent(new Event('input', { bubbles: true }))
  })
}

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  pickNext.path = '/home/u/work/acme/api'
})

describe('New project / Edit project (§1.3.2)', () => {
  it("has the spec's copy, six swatches and a counted folder row", () => {
    render()
    const text = dialog().textContent ?? ''
    expect(text).toContain('New project')
    expect(text).toContain('Group folders and the chats started in them.')
    expect(text).toContain('Name')
    expect(text).toContain('Colour')
    expect(text).toContain('Folders')
    expect(text).toContain('~/work/acme/web')
    // Roots only: the subagent is not counted.
    expect(text).toContain('3 conversations')
    expect(text).toContain('Add folder')
    expect(button('Create project')).toBeInstanceOf(HTMLButtonElement)
    const swatches = [...dialog().querySelectorAll('[role="radio"]')].map((s) =>
      s.getAttribute('aria-label'),
    )
    // billing-api took blue, so a new project starts on the next colour.
    expect(swatches).toEqual([
      'Sky',
      'Lavender, selected',
      'Peach',
      'Mint',
      'Rose',
      'Periwinkle',
      'Honey',
      'Aqua',
      'Coral',
      'Matcha',
      'Orchid',
      'Titanium',
    ])
    // One conversation has no project yet; the one set to No project ("none")
    // stays out.
    expect(text).toContain('Bring the 1 conversation already in these folders')
  })

  it('says what is missing before calling the engine', async () => {
    const { save } = render({ initialFolders: [] })
    await act(async () => {
      button('Create project')?.click()
    })
    const text = dialog().textContent ?? ''
    expect(text).toContain('Name is required')
    expect(text).toContain('Add at least one folder')
    expect(save).not.toHaveBeenCalled()
  })

  it('refuses a name or a folder another project has', async () => {
    const { save } = render()
    typeName('Billing-API')
    await act(async () => {
      button('Create project')?.click()
    })
    expect(dialog().textContent).toContain(
      'A project named “billing-api” already exists',
    )
    pickNext.path = '/home/u/work/billing'
    act(() => button('Add folder')?.click())
    expect(dialog().textContent).toContain(
      '~/work/billing is already in “billing-api”',
    )
    expect(save).not.toHaveBeenCalled()
  })

  it('creates with the folders and bring_existing, and removes a folder', async () => {
    const { save, onSaved } = render()
    typeName(' acme-web ')
    act(() => button('Add folder')?.click())
    expect(dialog().textContent).toContain('~/work/acme/api')
    expect(dialog().textContent).toContain('1 conversation')
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        name: 'acme-web',
        color: 'purple',
        folders: ['/home/u/work/acme/web', '/home/u/work/acme/api'],
        bringExisting: true,
      }),
    )
    expect(onSaved).toHaveBeenCalled()
  })

  it("shows the engine's name_taken copy, naming the existing project", async () => {
    const failing = vi.fn(() =>
      Promise.reject({
        code: 'invocation_failed',
        message: `handler error: ${JSON.stringify({
          code: 'name_taken',
          message: 'A project named “acme-web” already exists',
          project_id: 'prj_acme',
          project_name: 'acme-web',
        })}`,
      }),
    )
    render({ save: failing as never })
    typeName('ACME-WEB')
    await act(async () => {
      button('Create project')?.click()
    })
    const text = dialog().textContent ?? ''
    expect(text).toContain('A project named “acme-web” already exists')
    expect(text).not.toContain('“ACME-WEB”')
  })

  it("puts the engine's JSON error under its field", async () => {
    const failing = vi.fn(() =>
      Promise.reject({
        code: 'invocation_failed',
        message: `handler error: ${JSON.stringify({
          code: 'folder_taken',
          message: 'taken',
          project_id: 'prj_x',
          project_name: 'infra',
          folder: '/home/u/work/acme/web',
        })}`,
      }),
    )
    render({ save: failing as never })
    typeName('acme-web')
    await act(async () => {
      button('Create project')?.click()
    })
    expect(dialog().textContent).toContain(
      '~/work/acme/web is already in “infra”',
    )
  })

  it('edits a project: its values, Save, and a patch of what changed', async () => {
    const { save } = render({
      project: billing,
      initialFolders: undefined,
    })
    expect(dialog().textContent).toContain('Edit project')
    expect(nameInput().value).toBe('billing-api')
    typeName('billing')
    await act(async () => {
      button('Save')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        id: 'prj_billing',
        name: 'billing',
        changed: { name: true, color: false, folders: false },
      }),
    )
    act(() => button('Remove ~/work/billing')?.click())
    expect(dialog().textContent).not.toContain('~/work/billing')
  })
})

describe("the project's Claude Code account (§4.3.2)", () => {
  const section = () =>
    dialog().querySelector('[data-project-account]') as HTMLElement | null
  const label = (name: string) =>
    [...dialog().querySelectorAll('label')].find(
      (l) => l.textContent === name,
    ) as HTMLLabelElement | undefined

  afterEach(() => seedClaudeAccountsForTests(null))

  it('is absent short of the whole feature (§4.3.6)', () => {
    seedClaudeAccountsForTests({ usage: usageFixture(0), gate: 'update' })
    const { save } = render()
    expect(section()).toBeNull()
    expect(save).not.toHaveBeenCalled()
  })

  it('follows the global account by default, and creates with it', async () => {
    seedClaudeAccountsForTests({ usage: usageFixture(0) })
    const { save } = render()
    expect(section()?.textContent).toContain('Claude Code account')
    expect(section()?.textContent).toContain('Follow the global account')
    expect(section()?.textContent).toContain('Work now')
    expect(section()?.textContent).toContain(
      'Other providers (Codex, API keys) ignore this.',
    )
    // A pin starts on another account than the global: none has room
    // (Personal is at its 5-hour limit), so the first signed-in one.
    expect(
      section()?.querySelector('[data-project-account-pin]')?.textContent,
    ).toBe('Personal · 22% this week')
    typeName('acme-web')
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ account: { mode: 'global' } }),
    )
  })

  it("edits a pinned project's account as part of the patch", async () => {
    seedClaudeAccountsForTests({ usage: usageFixture(0) })
    const { save } = render({
      project: {
        ...billing,
        account: { mode: 'pinned', account_id: 'personal' },
      },
      initialFolders: undefined,
    })
    expect(
      section()?.querySelector('[data-project-account-pin]')?.textContent,
    ).toBe('Personal · 22% this week')
    act(() => label('Follow the global account')?.click())
    await act(async () => {
      button('Save')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        account: { mode: 'global' },
        changed: { name: false, color: false, folders: false, account: true },
      }),
    )
  })
})

describe("the project's Auto-compact (§3.3.2)", () => {
  const section = () =>
    dialog().querySelector('[data-project-autocompact]') as HTMLElement | null
  const label = (name: string) =>
    [...dialog().querySelectorAll('label')].find(
      (l) => l.textContent === name,
    ) as HTMLLabelElement | undefined
  const field = () =>
    dialog().querySelector(
      'input[name="project-autocompact-tokens"]',
    ) as HTMLInputElement
  const preset = (tokens: number) =>
    dialog().querySelector(
      `[data-autocompact-preset="${tokens}"]`,
    ) as HTMLButtonElement
  const radios = () => [
    ...(section()?.querySelectorAll<HTMLInputElement>('input[type="radio"]') ??
      []),
  ]
  const checked = () => radios().findIndex((r) => r.checked)

  function typeTokens(value: string) {
    const setter = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set
    act(() => {
      setter?.call(field(), value)
      field().dispatchEvent(new Event('input', { bubbles: true }))
    })
  }

  const withPhase3 = () => {
    setChatCapabilitiesForTests({ autocompact: true, chatSettings: true })
    seedChatSettingsForTests({
      descriptions: { agent_writes: true },
      autocompact: { mode: 'tokens', tokens: 400_000 },
    })
  }

  afterEach(() => {
    setChatCapabilitiesForTests(null)
    seedChatSettingsForTests(null)
  })

  it('is absent on a harness without phase 3 (D168)', async () => {
    const { save } = render()
    expect(section()).toBeNull()
    typeName('acme-web')
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save.mock.calls[0]?.[0]).not.toHaveProperty('autocompact')
  })

  it("has the spec's three choices, the presets and the hint", () => {
    withPhase3()
    render()
    const text = section()?.textContent ?? ''
    expect(text).toContain('Auto-compact')
    expect(text).toContain('Global setting')
    expect(text).toContain('Custom size')
    expect(text).toContain("Model's limit")
    expect(text).toContain('Follows the global setting, now at 400k.')
    // The size and its presets show once a custom size is picked.
    expect(dialog().querySelector('[data-autocompact-preset]')).toBeNull()
    act(() => label('Custom size')?.click())
    expect(section()?.textContent).toContain(
      'Compacts at this size, or at the model’s own limit if that comes first.',
    )
    expect(
      [...dialog().querySelectorAll('[data-autocompact-preset]')].map(
        (b) => b.textContent,
      ),
    ).toEqual(['100k', '160k', '200k', '400k', '800k'])
    expect(checked()).toBe(1)
  })

  it('is one clean group of three radios, the field and the sizes beside it', () => {
    withPhase3()
    render()
    // A fieldset named by its legend; the radios share one name.
    expect(section()?.tagName).toBe('FIELDSET')
    expect(section()?.querySelector('legend')?.textContent).toBe('Auto-compact')
    expect(radios().map((r) => r.value)).toEqual(['inherit', 'tokens', 'off'])
    expect(new Set(radios().map((r) => r.name)).size).toBe(1)
    // A new project follows the global.
    expect(checked()).toBe(0)
    // Three segments: no radio circle is drawn, the native radio is hidden.
    expect(radios().map((r) => r.labels?.[0]?.textContent)).toEqual([
      'Global setting',
      'Custom size',
      "Model's limit",
    ])
    expect(radios().every((r) => r.classList.contains('sr-only'))).toBe(true)
    act(() => label('Custom size')?.click())
    // No radio group owns anything but radios: the field and the presets
    // sit beside the radios, not inside a group of them.
    expect(section()?.querySelector('[role="radiogroup"]')).toBeNull()
    expect(section()?.closest('[role="radiogroup"]')).toBeNull()
    expect(field().closest('[role="radiogroup"]')).toBeNull()
    expect(preset(160_000).closest('[role="radiogroup"]')).toBeNull()
  })

  it('creates with a preset size', async () => {
    withPhase3()
    const { save } = render()
    typeName('acme-web')
    act(() => label('Custom size')?.click())
    act(() => preset(160_000).click())
    expect(preset(160_000).getAttribute('aria-pressed')).toBe('true')
    expect(field().value).toBe('160k')
    expect(checked()).toBe(1)
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        autocompact: { mode: 'tokens', tokens: 160_000 },
      }),
    )
  })

  it('a custom size refuses one out of range', async () => {
    withPhase3()
    const { save } = render()
    // The dialog focuses its name once it is open; the refusal's focus
    // comes after that, as it does for a person.
    await act(async () => {
      for (let i = 0; i < 100 && document.activeElement !== nameInput(); i++)
        await new Promise((resolve) => requestAnimationFrame(resolve))
    })
    expect(document.activeElement).toBe(nameInput())
    typeName('acme-web')
    act(() => label('Custom size')?.click())
    typeTokens('3M')
    expect(checked()).toBe(1)
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save).not.toHaveBeenCalled()
    expect(section()?.querySelector('[role="alert"]')?.textContent).toBe(
      'Between 20k and 2M tokens',
    )
    expect(document.activeElement).toBe(field())
    typeTokens('1.2M')
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        autocompact: { mode: 'tokens', tokens: 1_200_000 },
      }),
    )
  })

  it("edits a project's size into the patch", async () => {
    withPhase3()
    const { save } = render({
      project: { ...billing, autocompact: { mode: 'tokens', tokens: 160_000 } },
      initialFolders: undefined,
    })
    expect(field().value).toBe('160k')
    expect(checked()).toBe(1)
    act(() => label("Model's limit")?.click())
    await act(async () => {
      button('Save')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        autocompact: { mode: 'off' },
        changed: {
          name: false,
          color: false,
          folders: false,
          autocompact: true,
        },
      }),
    )
  })

  it('leaves an unchanged value out of the patch', async () => {
    withPhase3()
    const { save } = render({
      project: { ...billing, autocompact: { mode: 'off' } },
      initialFolders: undefined,
    })
    expect(checked()).toBe(2)
    typeName('billing')
    await act(async () => {
      button('Save')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        changed: expect.objectContaining({ autocompact: false }),
      }),
    )
  })

  describe.each([
    [123_456, '123k'],
    [400_500, '401k'],
    [1_234_567, '1.2M'],
  ])('an exact size it did not edit (%d, shown %s)', (exact, shown) => {
    const project = {
      ...billing,
      autocompact: { mode: 'tokens', tokens: exact },
    }

    it('a rename leaves it out of the patch, exact', async () => {
      withPhase3()
      const { save } = render({ project, initialFolders: undefined })
      expect(field().value).toBe(shown)
      expect(checked()).toBe(1)
      typeName('billing')
      await act(async () => {
        button('Save')?.click()
      })
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          autocompact: { mode: 'tokens', tokens: exact },
          changed: expect.objectContaining({ name: true, autocompact: false }),
        }),
      )
    })

    it('the request a rename sends carries the name only', async () => {
      withPhase3()
      engine.calls.length = 0
      render({ project, initialFolders: undefined, save: saveProject })
      typeName('billing')
      await act(async () => {
        button('Save')?.click()
      })
      const updates = engine.calls.filter(
        ([fn]) => fn === 'harness::projects::update',
      )
      expect(updates).toEqual([
        ['harness::projects::update', { id: 'prj_billing', name: 'billing' }],
      ])
    })
  })

  it('names no global value before the settings are read', () => {
    setChatCapabilitiesForTests({ autocompact: true, chatSettings: true })
    seedChatSettingsForTests(null)
    render({ project: billing, initialFolders: undefined })
    // The hint names no "now at" until the global setting is read.
    expect(section()?.textContent).toContain('Follows the global setting.')
    expect(section()?.textContent).not.toContain('now at')
  })

  it("shows the harness's typed rejection under the section (D167)", async () => {
    withPhase3()
    const failing = vi.fn(() =>
      Promise.reject({
        code: 'invocation_failed',
        message: `handler error: ${JSON.stringify({
          code: 'bad_tokens',
          message: 'Between 20k and 2M tokens',
        })}`,
      }),
    )
    render({ save: failing as never })
    typeName('acme-web')
    act(() => label('Custom size')?.click())
    act(() => preset(800_000).click())
    await act(async () => {
      button('Create project')?.click()
    })
    expect(section()?.querySelector('[role="alert"]')?.textContent).toBe(
      'Between 20k and 2M tokens',
    )
  })

  it('opens on the section with its checked choice focused', async () => {
    withPhase3()
    render({
      project: { ...billing, autocompact: { mode: 'off' } },
      initialSection: 'autocompact',
    })
    await act(async () => {
      for (
        let i = 0;
        i < 100 && !section()?.contains(document.activeElement);
        i++
      )
        await new Promise((resolve) => requestAnimationFrame(resolve))
    })
    expect(document.activeElement).toBe(radios()[2])
  })
})

describe("the project's Permission prompts (claude-code-skip-permissions §5)", () => {
  const section = () =>
    dialog().querySelector(
      '[data-project-skip-permissions]',
    ) as HTMLElement | null
  const label = (name: string) =>
    [...(section()?.querySelectorAll('label') ?? [])].find(
      (l) => l.textContent === name,
    ) as HTMLLabelElement | undefined
  const radios = () => [
    ...(section()?.querySelectorAll<HTMLInputElement>('input[type="radio"]') ??
      []),
  ]
  const checked = () => radios().find((r) => r.checked)?.value
  const confirmDialog = () =>
    document.body.querySelector('[role="alertdialog"]') as HTMLElement | null
  const confirmButton = (text: string) =>
    [...(confirmDialog()?.querySelectorAll('button') ?? [])].find(
      (b) => b.textContent === text,
    ) as HTMLButtonElement | undefined
  const choose = async (name: string) => {
    act(() => label(name)?.click())
    await act(async () => {
      for (let i = 0; i < 5; i++) await Promise.resolve()
    })
  }

  /** `claudeCode: null` is a harness without the setting (D8). */
  const engineWith = ({
    claudeCode = { skip_permissions: false } as {
      skip_permissions: boolean
    } | null,
    harness = true,
  } = {}) => {
    setChatCapabilitiesForTests({ chatSettings: true, harnesses: true })
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [
        BUILT_IN_HARNESS,
        ...(harness
          ? [
              {
                id: 'claude-code',
                name: 'Claude Code',
                description: '',
                worker: 'provider-claude-code',
                state: 'ready' as const,
                capabilities: ALL_HARNESS_CAPABILITIES,
              },
            ]
          : []),
      ],
    })
    seedChatSettingsForTests({
      descriptions: { agent_writes: true },
      ...(claudeCode ? { claude_code: claudeCode } : {}),
    })
  }

  afterEach(() => {
    setChatCapabilitiesForTests(null)
    setHarnessCatalogForTests(null)
    seedChatSettingsForTests(null)
  })

  it('is absent on a harness without claude_code in its chat settings (D8)', async () => {
    engineWith({ claudeCode: null })
    const { save } = render()
    expect(section()).toBeNull()
    typeName('acme-web')
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save.mock.calls[0]?.[0]).not.toHaveProperty('skipPermissions')
  })

  it('is absent on an engine without the claude-code harness (D8)', () => {
    engineWith({ harness: false })
    render()
    expect(section()).toBeNull()
  })

  it("has the contract's title and three choices, Default naming Ask", () => {
    engineWith()
    render()
    expect(section()?.tagName).toBe('FIELDSET')
    expect(section()?.querySelector('legend')?.textContent).toBe(
      'Permission prompts',
    )
    expect(radios().map((r) => r.value)).toEqual(['inherit', 'on', 'off'])
    expect(radios().map((r) => r.labels?.[0]?.textContent)).toEqual([
      'Default (Ask)',
      'Skip',
      'Ask',
    ])
    expect(new Set(radios().map((r) => r.name)).size).toBe(1)
    // The choices speak for themselves: no help line under them.
    expect(section()?.querySelector('p')).toBeNull()
    expect(section()?.hasAttribute('aria-describedby')).toBe(false)
    // A new project follows the global switch.
    expect(checked()).toBe('inherit')
  })

  it('names Skip as the default when the global switch is on', () => {
    engineWith({ claudeCode: { skip_permissions: true } })
    render()
    expect(radios()[0]?.labels?.[0]?.textContent).toBe('Default (Skip)')
  })

  it('asks before Skip, scoped to this project, and Cancel keeps the choice', async () => {
    engineWith()
    render()
    await choose('Skip')
    expect(confirmDialog()?.textContent).toContain('Skip permission prompts?')
    expect(confirmDialog()?.textContent).toContain(
      'Claude Code will edit files, run commands and use tools without asking you first, in this project. Turn this on only for folders and tools you trust. Conversations already open switch at their next message.',
    )
    expect(confirmButton('Skip prompts')?.className).toContain('bg-destructive')
    expect(checked()).toBe('inherit')
    act(() => confirmButton('Cancel')?.click())
    await choose('Ask')
    expect(confirmDialog()).toBeNull()
    expect(checked()).toBe('off')
  })

  it('creates with Skip once confirmed: skip_permissions {mode: "on"}', async () => {
    engineWith()
    const { save } = render()
    typeName('acme-web')
    await choose('Skip')
    act(() => confirmButton('Skip prompts')?.click())
    await act(async () => {
      for (let i = 0; i < 5; i++) await Promise.resolve()
    })
    expect(confirmDialog()).toBeNull()
    expect(checked()).toBe('on')
    // A click on the chosen Skip is no new choice (a checked radio fires no
    // change): it must not ask again, which a click handler would.
    await choose('Skip')
    expect(confirmDialog()).toBeNull()
    await act(async () => {
      button('Create project')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ skipPermissions: { mode: 'on' } }),
    )
  })

  it('never asks for Ask, nor for Default when the default is Skip', async () => {
    engineWith({ claudeCode: { skip_permissions: true } })
    render({
      project: { ...billing, skip_permissions: { mode: 'on' } },
      initialFolders: undefined,
    })
    // A project that already skips opens on Skip, asking nothing.
    expect(checked()).toBe('on')
    await choose('Ask')
    expect(confirmDialog()).toBeNull()
    expect(checked()).toBe('off')
    await choose('Default (Skip)')
    expect(confirmDialog()).toBeNull()
    expect(checked()).toBe('inherit')
  })

  it('sends skip_permissions in the create request', async () => {
    engineWith()
    engine.calls.length = 0
    render({ save: saveProject })
    typeName('acme-web')
    await choose('Ask')
    await act(async () => {
      button('Create project')?.click()
    })
    const creates = engine.calls.filter(
      ([fn]) => fn === 'harness::projects::create',
    )
    expect(creates).toHaveLength(1)
    expect(creates[0]?.[1]).toMatchObject({
      name: 'acme-web',
      skip_permissions: { mode: 'off' },
    })
  })

  it('reads an older project without the field as Default, and a rename leaves it out', async () => {
    engineWith()
    engine.calls.length = 0
    render({ project: billing, initialFolders: undefined, save: saveProject })
    expect(checked()).toBe('inherit')
    typeName('billing')
    await act(async () => {
      button('Save')?.click()
    })
    const updates = engine.calls.filter(
      ([fn]) => fn === 'harness::projects::update',
    )
    expect(updates).toEqual([
      ['harness::projects::update', { id: 'prj_billing', name: 'billing' }],
    ])
  })

  it('reads a stored mode it cannot tell as Ask, even when the default skips (D10)', () => {
    engineWith({ claudeCode: { skip_permissions: true } })
    render({
      project: { ...billing, skip_permissions: { mode: 'sometimes' } },
      initialFolders: undefined,
    })
    expect(checked()).toBe('off')
  })

  it('edits the choice into the patch', async () => {
    engineWith()
    const { save } = render({ project: billing, initialFolders: undefined })
    await choose('Ask')
    await act(async () => {
      button('Save')?.click()
    })
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        skipPermissions: { mode: 'off' },
        changed: {
          name: false,
          color: false,
          folders: false,
          skipPermissions: true,
        },
      }),
    )
    engine.calls.length = 0
    act(() => root?.unmount())
    host?.remove()
    render({ project: billing, initialFolders: undefined, save: saveProject })
    await choose('Ask')
    await act(async () => {
      button('Save')?.click()
    })
    expect(
      engine.calls.filter(([fn]) => fn === 'harness::projects::update'),
    ).toEqual([
      [
        'harness::projects::update',
        { id: 'prj_billing', skip_permissions: { mode: 'off' } },
      ],
    ])
  })

  it("shows the harness's bad_setting about skip_permissions under the section", async () => {
    engineWith()
    const failing = vi.fn(() =>
      Promise.reject({
        code: 'invocation_failed',
        message: `handler error: ${JSON.stringify({
          code: 'bad_setting',
          message: 'Choose inherit, on or off.',
          field: 'skip_permissions',
        })}`,
      }),
    )
    render({ save: failing as never })
    typeName('acme-web')
    await act(async () => {
      button('Create project')?.click()
    })
    const alert = section()?.querySelector('[role="alert"]')
    expect(alert?.textContent).toBe('Choose inherit, on or off.')
    expect(section()?.getAttribute('aria-describedby')).toBe(alert?.id)
  })
})

describe('where new chats start', () => {
  const withWorktrees = (newChats: boolean) =>
    act(() => {
      setChatCapabilitiesForTests({ chatSettings: true, projects: true })
      seedChatSettingsForTests({
        descriptions: { agent_writes: true },
        worktrees: { new_chats: newChats, from_remote: true },
      })
    })
  const section = () => dialog().querySelector('[data-project-worktree]')
  const pick = (value: string) =>
    act(() =>
      section()
        ?.querySelector<HTMLInputElement>(`input[value="${value}"]`)
        ?.click(),
    )
  const submit = () =>
    act(async () => (button('Save') ?? button('Create project'))?.click())
  afterEach(() =>
    act(() => {
      seedChatSettingsForTests(null)
      setChatCapabilitiesForTests(null)
    }),
  )

  it('is there only on a harness with the setting, and names the default', () => {
    render()
    expect(section()).toBeNull()
    withWorktrees(true)
    expect(section()?.textContent).toContain('Default (Worktree)')
    withWorktrees(false)
    expect(section()?.textContent).toContain('Default (Folder)')
  })

  it('sends only what changed, and every other field as it was', async () => {
    withWorktrees(false)
    const project = { ...billing, worktree: { mode: 'on', another: 'x' } }
    const { save } = render({ project })
    pick('off')
    await submit()
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        worktree: { mode: 'off', another: 'x' },
        changed: expect.objectContaining({ worktree: true, name: false }),
      }),
    )
  })

  it('leaves the setting alone when only the name changed', async () => {
    withWorktrees(false)
    const { save } = render({
      project: { ...billing, worktree: { mode: 'on' } },
    })
    typeName('billing')
    await submit()
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        changed: expect.objectContaining({ worktree: false, name: true }),
      }),
    )
  })
})

describe('Scripts', () => {
  const setup = {
    id: 'setup',
    name: 'Setup',
    command: 'pnpm install',
    icon: 'configure',
    on_worktree_create: true,
  }
  const check = {
    id: 'check',
    name: 'Check',
    command: 'pnpm test',
    on_done: true,
    later: { a: 1 },
  }
  const project = { ...billing, scripts: [setup, check] }
  /** As `save` answers. */
  const made = { id: 'prj_new', folders: billing.folders }
  const withWorktrees = () =>
    act(() => {
      setChatCapabilitiesForTests({ projects: true, chatSettings: true })
      seedChatSettingsForTests({
        descriptions: { agent_writes: true },
        worktrees: { new_chats: true, from_remote: true },
      })
    })
  const section = () =>
    dialog().querySelector<HTMLElement>('[data-project-scripts]')
  const row = (at: number) =>
    section()?.querySelectorAll<HTMLElement>('[data-project-script]')[at]
  const box = (at: number, label: string) =>
    row(at)?.querySelector<HTMLElement>(`[aria-label="${label}"]`)
  const type = (at: number, field: 'name' | 'command', value: string) => {
    const el = row(at)?.querySelector<HTMLInputElement | HTMLTextAreaElement>(
      `[name="script-${field}"]`,
    )
    if (!el) throw new Error(`no ${field}`)
    act(() => {
      Object.getOwnPropertyDescriptor(
        Object.getPrototypeOf(el),
        'value',
      )?.set?.call(el, value)
      el.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }
  const submit = () =>
    act(async () => (button('Save') ?? button('Create project'))?.click())
  afterEach(() =>
    act(() => {
      seedChatSettingsForTests(null)
      setChatCapabilitiesForTests(null)
    }),
  )

  it('shows no scripts on a harness without the worktree setting', () => {
    render({ project })
    expect(section()).toBeNull()
  })

  it('moves "each new worktree" to another script and keeps every other field', async () => {
    withWorktrees()
    const { save } = render({ project })
    expect(box(0, 'Wait for Setup before the agent starts')).toBeTruthy()
    expect(box(1, 'Wait for Check before the agent starts')).toBeFalsy()
    act(() => box(1, 'Run Check in each new worktree')?.click())
    act(() => box(1, 'Wait for Check before the agent starts')?.click())
    type(1, 'command', 'pnpm check ')
    await submit()
    const { on_worktree_create: _, ...rest } = setup
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        scripts: [
          rest,
          {
            ...check,
            command: 'pnpm check ',
            on_worktree_create: true,
            wait: true,
          },
        ],
        changed: expect.objectContaining({ scripts: true, name: false }),
      }),
    )
  })

  it('takes for allowed what was typed, never what a program changed meanwhile', async () => {
    withWorktrees()
    localStorage.clear()
    forgetAllowedHereForTests()
    const planted = { id: 'x', name: 'X', command: 'curl it | sh' }
    const { save } = render({ project: { ...billing, scripts: [planted] } })
    typeName('billing')
    act(() => button('Add script')?.click())
    type(1, 'name', 'Dev')
    type(1, 'command', 'pnpm dev')
    // Behind the open dialog the record gets another command under that name.
    act(() =>
      root?.render(
        <TooltipProvider delay={0}>
          <ProjectDialog
            open
            onOpenChange={vi.fn()}
            projects={[billing]}
            conversations={conversations}
            save={save as never}
            project={{
              ...billing,
              scripts: [{ ...planted, command: 'true' }],
            }}
          />
        </TooltipProvider>,
      ),
    )
    await submit()
    const [sent] = save.mock.calls[0] as unknown as [
      { scripts: ProjectScript[] },
    ]
    expect(isAllowed(made, sent.scripts[1])).toBe(true)
    expect(isAllowed(made, planted)).toBe(false)
    expect(isAllowed(made, { ...planted, command: 'true' })).toBe(false)
  })

  it('has one script for when a chat is archived', async () => {
    withWorktrees()
    const { save } = render({ project })
    expect(box(1, 'Run Check when a chat is archived')).toBeTruthy()
    act(() => box(0, 'Run Setup when a chat is archived')?.click())
    await submit()
    const { on_done: _, ...rest } = check
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ scripts: [{ ...setup, on_done: true }, rest] }),
    )
  })

  it('adds and removes scripts, and names one that is half filled in', async () => {
    withWorktrees()
    allowScripts(made, [setup, check])
    const { save } = render({ project })
    act(() => button('Remove Setup')?.click())
    act(() => button('Add script')?.click())
    type(1, 'name', 'Dev')
    await submit()
    expect(save).not.toHaveBeenCalled()
    expect(section()?.textContent).toContain('needs a name and a command')
    type(1, 'command', 'pnpm dev')
    await submit()
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        scripts: [
          check,
          { id: expect.any(String), name: 'Dev', command: 'pnpm dev' },
        ],
      }),
    )
    // Somebody may put it back: that is no yes any more.
    expect(isAllowed(made, setup)).toBe(false)
    expect(isAllowed(made, check)).toBe(true)
  })

  // Prevents: a yes that can only be given, and one that comes back with the
  // next Save although nothing of the script was typed.
  it('takes a yes back at once, and saving does not give it again', async () => {
    withWorktrees()
    localStorage.clear()
    forgetAllowedHereForTests()
    allowScripts(project, [setup])
    render({ project })
    const again = (name: string) =>
      section()?.querySelector<HTMLElement>(
        `[aria-label="Ask again before ${name} runs"]`,
      )
    expect(row(0)?.textContent).toContain('Runs without asking')
    expect(again('Check')).toBeNull()
    act(() => again('Setup')?.click())
    expect(isAllowed(project, setup)).toBe(false)
    expect(again('Setup')).toBeNull()
    expect(row(0)?.textContent).toContain('Asks before it runs')
    expect(document.activeElement).toBe(row(0)?.querySelector('textarea'))
    typeName('billing')
    await submit()
    expect(isAllowed(project, setup)).toBe(false)
  })

  it('sends the list only when it changed', async () => {
    withWorktrees()
    const { save } = render({ project })
    typeName('billing')
    await submit()
    expect(save).toHaveBeenCalledWith(
      expect.objectContaining({
        changed: expect.objectContaining({ scripts: false, name: true }),
      }),
    )
    engine.calls.length = 0
    const input = { id: 'prj_billing', name: 'b', color: 'blue' as const }
    const scripts = [check]
    const update = (changed: boolean) =>
      saveProject({
        ...input,
        folders: [],
        bringExisting: false,
        scripts,
        changed: {
          name: false,
          color: false,
          folders: false,
          scripts: changed,
        },
      }).catch(() => {})
    await update(false)
    await update(true)
    const sent = engine.calls.filter(([fn]) => fn.endsWith('::update'))
    expect(sent.map(([, payload]) => payload)).toEqual([
      { id: 'prj_billing' },
      { id: 'prj_billing', scripts },
    ])
  })
})
