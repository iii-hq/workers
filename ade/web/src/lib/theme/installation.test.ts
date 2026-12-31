// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  APPEARANCE_KEY,
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '../appearance-prefs'
import { partEntries } from '../part-entries'
import { showAgentLook } from './agent-look'
import {
  canKeep,
  choose,
  chooseOffered,
  keepAgentLook,
  onScreen,
  undoAgentLook,
} from './chosen'
import { chooseThemes, chosenTheme, subscribeColors } from './colors'
import {
  deleteTheme,
  forgetServerForTest,
  readInstallation,
  saveTheme,
} from './installation'
import {
  type AddedTheme,
  addedThemes,
  areInstalled,
  findTheme,
  saveHere,
} from './library'

const theme = (id: string, L = 0.2): AddedTheme => ({
  id,
  name: id,
  dark: { colors: { background: `oklch(${L} 0 0)` } },
})
const offered = (id: string, L = 0.2): AddedTheme => ({
  ...theme(id, L),
  by_agent: true,
  offered: true,
})

/** What the ADE worker does, as far as a browser sees it. */
function worker(...stored: AddedTheme[]) {
  const it = {
    stored,
    calls: [] as string[],
    change: undefined as unknown,
    waits: true,
    fails: null as unknown,
    call: async <T>(name: string, input: Record<string, unknown> = {}) => {
      const what = name.replace('ade::themes::', '')
      it.calls.push(what)
      await Promise.resolve()
      if (it.fails) throw it.fails
      let answer: unknown = { ok: true }
      if (what === 'read') {
        answer = { themes: structuredClone(it.stored), change: it.change }
      } else if (what === 'save') {
        const saved = input.theme as AddedTheme
        const at = it.stored.findIndex(({ id }) => id === saved.id)
        it.stored[at < 0 ? it.stored.length : at] = structuredClone(saved)
      } else if (what === 'delete') {
        it.stored = it.stored.filter(({ id }) => id !== input.id)
      } else if (what === 'shown') {
        answer = { ok: it.waits }
      }
      return answer as T
    },
  }
  return it
}
const ids = (themes: readonly AddedTheme[]) => themes.map(({ id }) => id)

function reset() {
  forgetServerForTest()
  writeAppearance(DEFAULT_APPEARANCE)
  chooseThemes({ light: 'iii', dark: 'iii' })
  localStorage.clear()
}
beforeEach(reset)
afterEach(() => {
  vi.restoreAllMocks()
  reset()
})

describe('themes on the server', () => {
  it('stay in the browser with a worker that keeps none', async () => {
    const old = worker()
    old.fails = new Error('function_not_found')
    expect(await saveTheme(theme('nord'))).toBeNull()
    await expect(readInstallation(old)).rejects.toThrow()
    expect(ids(addedThemes())).toEqual(['nord'])
    expect(await deleteTheme('nord')).toBeNull()
    expect(addedThemes()).toEqual([])
    expect(old.calls).toEqual(['read'])
  })

  it('move over once, and are the same everywhere from then on', async () => {
    saveHere(theme('nord'))
    saveHere(theme('sky'))
    const ade = worker(theme('sky'), theme('sand'))
    await readInstallation(ade)
    expect(ids(ade.stored)).toEqual(['sky', 'sand', 'nord'])
    expect(ids(addedThemes())).toEqual(['sky', 'sand', 'nord'])
    expect(areInstalled()).toBe(true)
    // Deleted on another device: it doesn't come back from this one.
    ade.stored = [theme('sand')]
    ade.calls = []
    await readInstallation(ade)
    expect(ids(addedThemes())).toEqual(['sand'])
    expect(ade.calls).toEqual(['read'])
  })

  it('take the next free name where theirs is taken, and stay chosen', async () => {
    saveHere(theme('nord', 0.1))
    saveHere(theme('nord-2', 0.15))
    chooseThemes({ dark: 'nord' })
    const ade = worker(theme('nord', 0.3))
    await readInstallation(ade)
    expect(ids(ade.stored).sort()).toEqual(['nord', 'nord-2', 'nord-3'])
    const chosen = findTheme(chosenTheme('dark'))
    expect(chosen?.id).toBe('nord-3')
    expect(chosen?.dark?.colors.background).toBe('oklch(0.1 0 0)')
  })

  it('finish a move that stopped half-way without a second copy', async () => {
    saveHere(theme('a', 0.1))
    chooseThemes({ dark: 'a' })
    saveHere(theme('b'))
    const ade = worker(theme('a', 0.3))
    const { call } = ade
    ade.call = async (name, input) => {
      if ((input?.theme as AddedTheme)?.id === 'b') throw new Error('gone')
      return call(name, input)
    }
    for (let ring = 0; ring < 3; ring += 1) {
      await expect(readInstallation(ade)).rejects.toThrow()
    }
    expect(ids(addedThemes())).toEqual(['a', 'b'])
    // What is on the screen stays there meanwhile.
    expect(findTheme(chosenTheme('dark'))?.id).toBe('a')
    ade.call = call
    // Two tabs at once, too.
    await Promise.all([readInstallation(ade), readInstallation(ade)])
    expect(ids(ade.stored)).toEqual(['a', 'a-2', 'b'])
    expect(chosenTheme('dark')).toBe('a-2')
  })

  it('are copied without cutting a sign in two', async () => {
    const name = `${'a'.repeat(45)}🌲🌲🌲`
    saveHere({ ...theme('forest', 0.1), name })
    const ade = worker(theme('forest', 0.3))
    await readInstallation(ade)
    expect(ade.stored[1].name).toBe(`${'a'.repeat(45)}🌲 2`)
  })

  it("don't lose what is saved or deleted while they move", async () => {
    saveHere(theme('a'))
    saveHere(theme('b'))
    const ade = worker()
    const move = readInstallation(ade)
    await vi.waitFor(() => expect(ade.calls).toContain('save'))
    const saved = saveTheme(theme('new'))
    const deleted = deleteTheme('a')
    await move
    expect([await saved, await deleted]).toEqual([null, null])
    expect(ids(ade.stored)).toEqual(['b', 'new'])
    expect(ids(addedThemes())).toEqual(['b', 'new'])
  })

  it('are saved there, or nothing changed', async () => {
    const ade = worker(theme('nord'))
    await readInstallation(ade)
    expect(await saveTheme(theme('north'))).toBeNull()
    expect(await deleteTheme('nord')).toBeNull()
    expect(ids(ade.stored)).toEqual(['north'])
    expect(ids(addedThemes())).toEqual(['north'])
    ade.fails = { code: 'THEMES_TOO_MANY', message: 'x' }
    expect(await saveTheme(theme('sky'))).toBe('too many')
    ade.fails = new Error('lost')
    expect(await saveTheme(theme('sky'))).toBe('not reached')
    expect(await deleteTheme('north')).toBe('not reached')
    expect(ids(addedThemes())).toEqual(['north'])
    // The next opening, before the server answers: not into the copy alone.
    forgetServerForTest()
    expect(await saveTheme(theme('sky'))).toBe('not reached')
    expect(ids(addedThemes())).toEqual(['north'])
  })

  it("don't lose a save to a list read just before it", async () => {
    const ade = worker()
    await readInstallation(ade)
    const { call } = ade
    let release = () => {}
    const held = new Promise<void>((resolve) => {
      release = resolve
    })
    let first = true
    ade.call = async <T>(name: string, input?: Record<string, unknown>) => {
      const answer = await call<T>(name, input)
      if (name.endsWith('read') && first) {
        first = false
        await held
      }
      return answer
    }
    const reading = readInstallation(ade)
    await saveTheme(theme('nord'))
    release()
    await reading
    expect(ids(addedThemes())).toEqual(['nord'])
  })

  it('come from it as names and plain colours only', async () => {
    const bad = {
      ...theme('bad'),
      css: 'x',
      dark: { colors: { background: '#102018', card: 'url(x)', evil: '#fff' } },
    }
    await readInstallation(worker(bad as AddedTheme, theme('grove')))
    const [only, ...others] = addedThemes()
    expect(others).toEqual([])
    expect(Object.keys(only)).toEqual(['id', 'name', 'dark'])
    expect(Object.keys(only.dark?.colors ?? {})).toEqual(['background'])
    expect(only.dark?.colors.background).toMatch(/^oklch\(/)
  })
})

describe("an agent's look", () => {
  let number = 0
  const change = (theme_id: string) => {
    number += 1
    return { id: `change-${number}`, session_id: 'chat', theme_id }
  }
  const painted = () => onScreen('dark', readAppearance())
  /** What the browser keeps of the choice. */
  const kept = (mode: 'light' | 'dark') =>
    JSON.parse(localStorage.getItem(`iii-part:console-colors-${mode}`) ?? '{}')
      .choice
  /** The agent sets `theme`, and this window has its chat open. */
  async function sets(ade: ReturnType<typeof worker>, next: AddedTheme) {
    ade.stored = [...ade.stored.filter(({ id }) => id !== next.id), next]
    ade.change = change(next.id)
    const now = await readInstallation(ade)
    if (now) await showAgentLook(now, 'dark', (id) => id === 'chat', ade)
  }

  it('lies over the choice, and Undo is back at it after any number of changes', async () => {
    choose({ light: 'grove', dark: 'ocean' })
    const ade = worker()
    await sets(ade, offered('agent-1', 0.2))
    expect(painted()).toMatchObject({ id: 'agent-1', byAgent: true })
    // It has no light colours: there it stays what it was.
    expect(onScreen('light', readAppearance()).id).toBe('grove')
    await sets(ade, offered('agent-1', 0.3))
    await sets(ade, offered('agent-2', 0.1))
    expect(painted().theme?.dark?.colors.background).toBe('oklch(0.1 0 0)')

    // A reload finds the same two things.
    const stored = JSON.parse(localStorage.getItem(APPEARANCE_KEY) ?? '{}')
    expect(kept('light')).toBe('ade:grove')
    expect(kept('dark')).toBe('ade:ocean')
    expect(stored.agentLook.id).toBe('agent-2')
    undoAgentLook()
    expect(painted()).toMatchObject({ id: 'ocean', byAgent: false })
  })

  it('shows only where its chat is open, once, and while the agent waits', async () => {
    const ade = worker(offered('agent-1'))
    const elsewhere = change('agent-1')
    await readInstallation(ade)
    await showAgentLook(elsewhere, 'dark', () => false, ade)
    expect(ade.calls).not.toContain('shown')
    expect(readAppearance().agentLook).toBeNull()

    ade.waits = false
    await showAgentLook(change('agent-1'), 'dark', () => true, ade)
    expect(ade.calls).toContain('shown')
    expect(readAppearance().agentLook).toBeNull()

    ade.waits = true
    const now = change('agent-1')
    await showAgentLook(now, 'dark', () => true, ade)
    undoAgentLook()
    // The next ring brings the same change again.
    await showAgentLook(now, 'dark', () => true, ade)
    expect(readAppearance().agentLook).toBeNull()
  })

  it('tells the agent what was moved, and whether it can be seen', async () => {
    const pale = { colors: { background: '#fff', foreground: '#fefefe' } }
    const ade = worker({ ...offered('agent-1'), dark: undefined, light: pale })
    await readInstallation(ade)
    const call = vi.spyOn(ade, 'call')
    await showAgentLook(change('agent-1'), 'dark', () => true, ade)
    expect(call).toHaveBeenCalledWith('ade::themes::shown', {
      change: `change-${number}`,
      adjusted: expect.arrayContaining(['foreground']),
      visible: false,
    })
  })

  it('stays as it was shown when the agent changes it for another window', async () => {
    const ade = worker()
    await sets(ade, offered('agent-1', 0.2))
    ade.stored = [offered('agent-1', 0.35)]
    ade.change = undefined
    await readInstallation(ade)
    expect(painted().theme?.dark?.colors.background).toBe('oklch(0.2 0 0)')
  })

  it('is the person’s once they keep it', async () => {
    choose({ light: 'grove' })
    const ade = worker()
    await sets(ade, offered('agent-1'))
    ade.fails = new Error('lost')
    expect(await keepAgentLook()).toBe('not reached')
    expect(readAppearance().agentLook?.id).toBe('agent-1')
    ade.fails = null
    expect(await keepAgentLook()).toBeNull()
    expect(ade.stored).toEqual([{ ...theme('agent-1'), by_agent: true }])
    expect(readAppearance().agentLook).toBeNull()
    expect(chosenTheme('light')).toBe('grove')
    expect(chosenTheme('dark')).toBe('agent-1')
  })

  it('is only chosen when it was kept and changed in another browser', async () => {
    const ade = worker()
    await sets(ade, offered('agent-1', 0.2))
    ade.stored = [theme('agent-1', 0.4)]
    ade.change = undefined
    await readInstallation(ade)
    expect(await keepAgentLook()).toBeNull()
    expect(ade.stored).toEqual([theme('agent-1', 0.4)])
    expect(painted()).toMatchObject({ id: 'agent-1', byAgent: false })
  })

  it('gives way to what the person does while the server is asked', async () => {
    choose({ dark: 'ocean' })
    const ade = worker()
    await sets(ade, offered('agent-1'))
    const keeping = keepAgentLook()
    undoAgentLook()
    await keeping
    expect(painted()).toMatchObject({ id: 'ocean', byAgent: false })
    const choosing = chooseOffered(offered('agent-2'), { dark: 'agent-2' })
    choose({ dark: 'iris' })
    await choosing
    expect(painted().id).toBe('iris')
    // The same in another tab, which only the storage tells of.
    await sets(ade, offered('agent-5'))
    const elsewhere = (change: object) => {
      const stored = JSON.parse(localStorage.getItem(APPEARANCE_KEY) ?? '{}')
      localStorage.setItem(
        APPEARANCE_KEY,
        JSON.stringify({ ...stored, ...change }),
      )
    }
    const undone = keepAgentLook()
    elsewhere({ agentLook: null })
    await undone
    expect(painted().id).toBe('iris')
    const other = chooseOffered(offered('agent-6'), { dark: 'agent-6' })
    const off = subscribeColors(() => {})
    const key = `iii-part:${partEntries.colorsDark}`
    localStorage.setItem(
      key,
      JSON.stringify({ choice: 'ade:grove', sent: true, met: true }),
    )
    window.dispatchEvent(new StorageEvent('storage', { key }))
    off()
    await other
    expect(painted().id).toBe('grove')
    // A second look of the agent's stays on the screen over what is kept.
    await sets(ade, offered('agent-7'))
    const first = keepAgentLook()
    const next = offered('agent-8')
    elsewhere({ agentLook: { id: next.id, theme: next }, agentChange: 'next' })
    await first
    expect(chosenTheme('dark')).toBe('agent-7')
    expect(painted()).toMatchObject({ id: 'agent-8', byAgent: true })
    undoAgentLook()
    // Two that wait: the later one for each mode.
    const forest = offered('agent-3')
    await Promise.all([
      chooseOffered(forest, { dark: forest.id }),
      chooseOffered(forest, { light: forest.id }),
      chooseOffered(offered('agent-4'), { dark: 'agent-4' }),
    ])
    expect(chosenTheme('light')).toBe('agent-3')
    expect(chosenTheme('dark')).toBe('agent-4')
  })

  it('can only be undone on another engine, where the theme isn’t', async () => {
    const ade = worker()
    await sets(ade, offered('agent-1'))
    const look = readAppearance().agentLook
    expect(look && canKeep(look)).toBe(true)
    writeAppearance({ agentLook: look && { ...look, engine: 'another' } })
    ade.calls = []
    await keepAgentLook()
    expect(ade.calls).toEqual([])
    expect(readAppearance().agentLook?.id).toBe('agent-1')
  })

  it("brings back a person's theme that was deleted meanwhile", async () => {
    const ade = worker(theme('nord', 0.2))
    await sets(ade, theme('nord', 0.2))
    ade.stored = []
    ade.change = undefined
    await readInstallation(ade)
    expect(painted()).toMatchObject({ id: 'nord', byAgent: true })
    expect(await keepAgentLook()).toBeNull()
    expect(ade.stored).toEqual([theme('nord', 0.2)])
    expect(painted().theme?.dark?.colors.background).toBe('oklch(0.2 0 0)')
    expect(readAppearance().agentLook).toBeNull()
    expect(chosenTheme('dark')).toBe('nord')
  })

  it("can not be kept on another engine, a person's theme neither", async () => {
    const ade = worker(theme('nord'))
    await sets(ade, theme('nord'))
    const look = readAppearance().agentLook
    expect(look && canKeep(look)).toBe(true)
    writeAppearance({ agentLook: look && { ...look, engine: 'another' } })
    await keepAgentLook()
    expect(readAppearance().agentLook?.id).toBe('nord')
    expect(chosenTheme('dark')).toBe('iii')
  })

  it("can be iii's own look, for both modes", async () => {
    choose({ light: 'grove', dark: 'ocean' })
    const ade = worker()
    await readInstallation(ade)
    await showAgentLook(change('iii'), 'dark', () => true, ade)
    expect(painted()).toMatchObject({ id: 'iii', theme: undefined })
    await keepAgentLook()
    expect(readAppearance().agentLook).toBeNull()
    expect(chosenTheme('light')).toBe('iii')
    expect(chosenTheme('dark')).toBe('iii')
  })

  it('ends when the person chooses, and comes out of the storage only whole', () => {
    writeAppearance({ agentLook: { id: 'agent-1', theme: theme('agent-1') } })
    expect(painted().id).toBe('agent-1')
    choose({ dark: 'iris' })
    expect(painted()).toMatchObject({ id: 'iris', byAgent: false })
    for (const agentLook of [
      7,
      { id: 'agent-1' },
      { id: 'agent-1', theme: theme('other') },
      { id: 'a b', theme: theme('a b') },
    ]) {
      localStorage.setItem(APPEARANCE_KEY, JSON.stringify({ agentLook }))
      expect(readAppearance().agentLook).toBeNull()
    }
  })
})

it('has the themes until a reload in a browser that stores nothing', async () => {
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('full')
  })
  const ade = worker(theme('nord'))
  await readInstallation(ade)
  expect(ids(addedThemes())).toEqual(['nord'])
  expect(ade.calls.length).toBeLessThan(4)
})
