// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { parseHarnessCatalog } from '@/lib/harnesses'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import { HarnessPicker, type HarnessPickerProps } from './HarnessPicker'

vi.mock('@/pages/Configuration/lib/reveal-general-row', () => ({
  openGeneralSettingsRow: vi.fn(),
}))
vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

/** iii and a fake harness in each of the four states (part 1's check). */
const catalog = parseHarnessCatalog({
  default: 'iii',
  harnesses: [
    {
      id: 'iii',
      name: 'iii',
      description: 'Built in: any model, this engine’s functions, profiles',
      worker: 'harness',
      state: 'ready',
      capabilities: { model: true },
    },
    { id: 'alpha', name: 'Fake alpha', worker: 'fake-alpha', state: 'ready' },
    {
      id: 'beta',
      name: 'Fake beta',
      worker: 'fake-beta',
      state: 'sign_in',
      detail: 'Run beta login on this computer',
    },
    { id: 'gamma', name: 'Fake gamma', state: 'install' },
    { id: 'delta', name: 'Fake delta', state: 'soon' },
  ],
})

/** Codex hands a chat over between turns. */
const movable = parseHarnessCatalog({
  default: 'iii',
  harnesses: [
    { id: 'iii', name: 'iii', state: 'ready' },
    {
      id: 'codex',
      name: 'Codex',
      state: 'ready',
      capabilities: { switch_from: true, switch_to: true },
    },
  ],
})

let root: Root | undefined
afterEach(async () => {
  await act(async () => root?.unmount())
  document.body.replaceChildren()
  vi.clearAllMocks()
})

async function mount(props: Partial<HarnessPickerProps> = {}) {
  const onChange = vi.fn()
  const onOpen = vi.fn()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root?.render(
      <HarnessPicker
        catalog={catalog}
        value="iii"
        locked={false}
        onChange={onChange}
        onOpen={onOpen}
        {...props}
      />,
    ),
  )
  const trigger = document.querySelector<HTMLButtonElement>(
    '[aria-label^="Harness:"]',
  )
  await act(async () => trigger?.click())
  return { onChange, onOpen, trigger }
}

const row = (id: string) =>
  document.querySelector<HTMLButtonElement>(`[data-harness-row="${id}"]`)

describe('the Harness chip (chat harnesses M2)', () => {
  it('names the chat’s harness, and reads the catalogue again when it opens', async () => {
    const { trigger, onOpen } = await mount()
    expect(trigger?.getAttribute('aria-label')).toBe('Harness: iii')
    expect(trigger?.textContent).toContain('iii')
    expect(onOpen).toHaveBeenCalledTimes(1)
    // A short heading, no paragraph of explanation.
    expect(document.body.textContent).not.toContain('Runs the agent loop')
    expect(document.body.textContent).not.toContain(
      'Fixed after the first message',
    )
  })

  // Prevents: the harness's name keeping its width in a narrow composer
  // row while the model's name, the last to give way, is squeezed out.
  it('has a name the composer row folds away, down to the mark', async () => {
    const { trigger } = await mount()
    expect(trigger?.querySelector('.composer-fold-label')?.textContent).toBe(
      'iii',
    )
    const css = readFileSync(
      join(dirname(fileURLToPath(import.meta.url)), 'conversation-design.css'),
      'utf8',
    )
    // In a block of that width, whichever of the file's it is.
    const rule =
      /\[data-harness-trigger\]\s+:is\(\.composer-fold-label, \[data-iii-icon="chevron-down"\]\)\s*\{\s*display: none;/
    const blocks = css
      .split('@container (max-width: 30rem)')
      .slice(1)
      .map((rest) => rest.split('@container')[0])
    expect(blocks.some((block) => rule.test(block))).toBe(true)
  })

  it('lists every harness with its state; a soon one cannot be used', async () => {
    await mount()
    const rows = Array.from(
      document.querySelectorAll<HTMLButtonElement>('[data-harness-row]'),
    )
    expect(
      rows.map((r) => [
        r.dataset.harnessRow,
        r.dataset.harnessState,
        r.disabled,
      ]),
    ).toEqual([
      ['iii', 'ready', false],
      ['alpha', 'ready', false],
      ['beta', 'sign_in', false],
      ['gamma', 'install', false],
      ['delta', 'soon', true],
    ])
    // A ready harness shows no word, only its name (and the check when it
    // runs this chat); the state stays in the accessible name.
    expect(row('iii')?.textContent).not.toContain('Default')
    expect(row('iii')?.getAttribute('aria-label')).toContain('Default')
    expect(row('iii')?.getAttribute('aria-pressed')).toBe('true')
    expect(row('alpha')?.textContent).not.toContain('Ready')
    expect(row('alpha')?.getAttribute('aria-label')).toContain('Ready')
    expect(row('beta')?.textContent).toContain('Sign in')
    expect(row('beta')?.textContent).toContain(
      'Run beta login on this computer',
    )
    expect(row('gamma')?.textContent).toContain('Install')
    expect(row('delta')?.textContent).toContain('Soon')
  })

  it('a harness that needs a sign-in or an install leads to where that is done', async () => {
    const { onChange } = await mount()
    expect(row('beta')?.getAttribute('aria-label')).toBe(
      'Set up Fake beta in Settings (Sign in). Run beta login on this computer',
    )
    await act(async () => row('beta')?.click())
    expect(onChange).not.toHaveBeenCalled()
    expect(openGeneralSettingsRow).toHaveBeenCalledWith([
      'settings-general-harnesses',
    ])
  })

  it('says whether a draft can move later, from the harness chosen', async () => {
    await mount()
    expect(document.body.textContent).toContain('Fixed once the chat starts.')
    await act(async () => root?.unmount())
    document.body.replaceChildren()
    await mount({ catalog: movable, value: 'codex' })
    expect(document.body.textContent).toContain(
      'You can move the chat later, between turns.',
    )
  })

  it('on a started chat that can move, the heading says so', async () => {
    await mount({
      catalog: movable,
      value: 'codex',
      switchBlock: () => null,
    })
    expect(document.body.textContent).toContain('Move this chat to')
    expect(document.body.textContent).toContain(
      'The new agent gets the earlier messages as text.',
    )
  })

  it('picks a ready harness', async () => {
    const { onChange } = await mount()
    await act(async () => row('alpha')?.click())
    expect(onChange).toHaveBeenCalledWith('alpha')
  })

  it('is fixed after the first message (D5)', async () => {
    const { onChange } = await mount({ locked: true })
    expect(document.body.textContent).toContain('Fixed for this chat')
    expect(row('alpha')?.disabled).toBe(true)
    await act(async () => row('alpha')?.click())
    expect(onChange).not.toHaveBeenCalled()
  })

  it('on a started chat, says why each row can or cannot take the chat', async () => {
    const switchBlock = (entry: { id: string }) =>
      entry.id === 'iii' ? 'iii can’t take over a chat yet' : null
    const { onChange } = await mount({ value: 'alpha', switchBlock })
    expect(document.body.textContent).not.toContain('Fixed for this chat')
    expect(row('alpha')?.disabled).toBe(true)
    expect(row('iii')?.disabled).toBe(true)
    expect(row('iii')?.textContent).toContain('iii can’t take over a chat yet')
    expect(row('iii')?.getAttribute('aria-label')).toBe(
      'Run this chat on iii (Default). iii can’t take over a chat yet',
    )
    // A harness that is not ready still says what to do about it.
    expect(row('beta')?.disabled).toBe(false)
    expect(row('beta')?.textContent).toContain(
      'Run beta login on this computer',
    )
    await act(async () => row('iii')?.click())
    expect(onChange).not.toHaveBeenCalled()
  })

  it('on a started chat, picks a row the rule allows', async () => {
    const { onChange } = await mount({
      value: 'alpha',
      switchBlock: () => null,
    })
    expect(row('iii')?.disabled).toBe(false)
    await act(async () => row('iii')?.click())
    expect(onChange).toHaveBeenCalledWith('iii')
  })

  it('opens Settings › Harnesses from the heading’s Manage button', async () => {
    await mount()
    const manage = document.querySelector<HTMLButtonElement>(
      'button[aria-label="Manage harnesses"]',
    )
    expect(manage).not.toBeNull()
    await act(async () => manage?.click())
    expect(openGeneralSettingsRow).toHaveBeenCalledWith([
      'settings-general-harnesses',
    ])
  })
})
