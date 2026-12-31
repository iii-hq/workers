// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ConfigFormProps } from '@/types/injectable-ui'

/** The engine's configuration entry, which others write to as well. */
const engine = vi.hoisted(() => ({
  value: {} as Record<string, unknown>,
  writes: [] as unknown[],
  failRead: false,
  failWrite: false,
  /** An engine that knows `expected`. */
  compares: false,
  /** One that hands the entry to an older engine. */
  unsupported: false,
  beforeRead: undefined as undefined | (() => Promise<void>),
  beforeWrite: undefined as undefined | (() => void | Promise<void>),
  /** The next read answers with the value of now, but only then. */
  lateAnswer: undefined as undefined | Promise<void>,
  /** The next write waits for this. */
  lateWrite: undefined as undefined | Promise<void>,
  /** Calls under way, without those a test holds back. */
  open: 0,
}))

/** Waits for what a test lets go later; it doesn't count as under way. */
const held = async (until: Promise<void> | undefined) => {
  engine.open -= 1
  await until
  engine.open += 1
}
const counted = async <T,>(call: () => Promise<T>): Promise<T> => {
  engine.open += 1
  try {
    return await call()
  } finally {
    engine.open -= 1
  }
}

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: (id: string, payload: { value?: never; expected?: never }) =>
      counted(() => answer(id, payload)),
  }),
}))

const answer = async (
  id: string,
  payload: { value?: never; expected?: never },
) => {
  if (id === 'configuration::get') {
    if (engine.failRead) throw new Error('the engine did not answer')
    const hold = engine.beforeRead
    engine.beforeRead = undefined
    await hold?.()
    const value = structuredClone(engine.value)
    const late = engine.lateAnswer
    engine.lateAnswer = undefined
    await held(late)
    return { id: 'demo', value }
  }
  if (id === 'configuration::set') {
    await engine.beforeWrite?.()
    const late = engine.lateWrite
    engine.lateWrite = undefined
    await held(late)
    if (engine.failWrite) throw new Error('the disk is full')
    if (engine.unsupported && 'expected' in payload) {
      throw Object.assign(new Error('no'), { code: 'EXPECTED_UNSUPPORTED' })
    }
    if (
      engine.compares &&
      JSON.stringify(payload.expected) !== JSON.stringify(engine.value)
    ) {
      throw Object.assign(new Error('changed'), { code: 'VALUE_CHANGED' })
    }
    const old_value = engine.value
    engine.value = structuredClone(payload.value) as never
    engine.writes.push(payload.value)
    return { old_value, new_value: structuredClone(engine.value) }
  }
  throw new Error(`unexpected call ${id}`)
}

let form: ConfigFormProps
vi.mock('@/lib/ui-slots', () => ({
  useExtConfigForm: () => ({
    component: (props: ConfigFormProps) => {
      form = props
      return <output>{JSON.stringify(props.value)}</output>
    },
  }),
  useUiAssetsStatus: () => 'ready',
  isExtConfigFormPending: () => false,
}))

import { configurationKeys } from './hooks'
import { WorkerEditor } from './WorkerEditor'

const ENTRY = {
  id: 'demo',
  name: 'Demo',
  description: '',
  schema: {
    type: 'object',
    properties: {
      limit: { type: 'integer', maximum: 100 },
      mode: { type: 'string' },
      api_key: { type: 'string', writeOnly: true },
    },
  },
}

let container: HTMLDivElement
let root: Root
let queries: QueryClient

/**
 * Until no call is under way and the page has taken in every answer: the query
 * client passes those on in a timer of its own, a turn after the call.
 */
const settle = async () => {
  for (let quiet = 0; quiet < 3; quiet = engine.open > 0 ? 0 : quiet + 1) {
    await act(async () => void (await new Promise((next) => setTimeout(next))))
  }
}
const button = (name: string) =>
  [...container.querySelectorAll('button')].find(
    (item) => (item.getAttribute('aria-label') ?? item.textContent) === name,
  )
const press = async (name: string) => {
  const target = button(name)
  if (!target) throw new Error(`no button "${name}"`)
  await act(async () => target.click())
  await settle()
}
// The plain ones are for the engine's hooks: those run inside the `act` of the
// press that called it, and a second `act` there breaks every later one.
/** What the page does when the engine reports a change. */
const readAgainNow = () =>
  queries.invalidateQueries({ queryKey: configurationKeys.rawValue('demo') })
const readAgain = async () => {
  await act(readAgainNow)
  await settle()
}
const editNow = (patch: Record<string, unknown>) =>
  form.onChange({ ...(form.value as object), ...patch } as never)
const edit = (patch: Record<string, unknown>) => act(() => editNow(patch))
const leaveField = () =>
  act(
    () =>
      void container
        .querySelector('output')
        ?.dispatchEvent(new FocusEvent('focusout', { bubbles: true })),
  )
const notice = () =>
  container.querySelector('[aria-label="Settings changed elsewhere"]')

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  engine.value = { limit: 3, mode: 'fast', api_key: 'one' }
  engine.writes = []
  engine.failRead = false
  engine.failWrite = false
  engine.compares = false
  engine.unsupported = false
  engine.beforeRead = undefined
  engine.beforeWrite = undefined
  engine.lateAnswer = undefined
  engine.lateWrite = undefined
  engine.open = 0
  queries = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <WorkerEditor entry={ENTRY} onDirtyChange={() => undefined} />
      </QueryClientProvider>,
    ),
  )
  await vi.waitFor(async () => {
    await settle()
    expect(container.querySelector('output')).not.toBeNull()
  })
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

describe('WorkerEditor when the entry changes while it is open', () => {
  it('saves only the edited setting and keeps the one changed elsewhere', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, mode: 'slow' }
    await press('Save changes')
    expect(engine.value).toEqual({ limit: 5, mode: 'slow', api_key: 'one' })
    expect(form.value).toEqual(engine.value)
    expect(notice()).toBeNull()
  })

  it('writes nothing until the operator chose between two values', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    expect(engine.writes).toEqual([])
    expect(notice()?.textContent).toContain('limit')
    expect(notice()?.textContent).toContain('5')
    expect(notice()?.textContent).toContain('9')
    expect(button('Save changes')?.disabled).toBe(true)

    await press('Keep your value for limit')
    expect(notice()).toBeNull()
    await press('Save changes')
    expect(engine.value).toMatchObject({ limit: 5 })
  })

  it('takes the saved value and has nothing left to save', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    await press('Use the saved value for limit')
    expect(form.value).toMatchObject({ limit: 9 })
    // Nothing is left to save: the bar fades out with the notice in it.
    await vi.waitFor(() => expect(notice()).toBeNull())
    expect(engine.writes).toEqual([])
  })

  it('asks again when the value changes once more after the choice', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    await press('Keep your value for limit')
    engine.value = { ...engine.value, limit: 11 }
    await press('Save changes')
    expect(engine.writes).toEqual([])
    expect(notice()?.textContent).toContain('11')
  })

  it('still asks when the page read the change while Save was reading', async () => {
    edit({ limit: 5 })
    engine.beforeRead = async () => {
      engine.value = { ...engine.value, limit: 9 }
      await readAgainNow()
    }
    await press('Save changes')
    expect(engine.writes).toEqual([])
    expect(notice()?.textContent).toContain('9')
  })

  it('keeps its edits and what they are compared with when a write fails', async () => {
    edit({ limit: 5 })
    engine.failWrite = true
    await press('Save changes')
    expect(container.textContent).toContain('the disk is full')
    engine.failWrite = false
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    expect(engine.writes).toEqual([])
    expect(notice()).not.toBeNull()
  })

  it('keeps the edits when an older read lands during a write that fails', async () => {
    edit({ limit: 5 })
    engine.failWrite = true
    engine.beforeWrite = () => {
      engine.value = { ...engine.value, mode: 'slow' }
      queries.setQueryData(configurationKeys.rawValue('demo'), engine.value)
    }
    await press('Save changes')
    expect(container.textContent).toContain('the disk is full')
    expect(form.value).toMatchObject({ limit: 5 })
    engine.failWrite = false
    engine.beforeWrite = undefined
    await press('Save changes')
    expect(engine.value).toMatchObject({ limit: 5, mode: 'slow' })
  })

  it('takes a change it was told of during a write that failed', async () => {
    edit({ limit: 5 })
    engine.failWrite = true
    let refuse = () => {}
    engine.lateWrite = new Promise((done) => {
      refuse = done
    })
    await press('Save changes')
    engine.value = { ...engine.value, mode: 'slow' }
    await readAgain()
    // Not while the write is under way.
    expect(form.value).toMatchObject({ mode: 'fast' })
    refuse()
    await settle()
    expect(container.textContent).toContain('the disk is full')
    expect(form.value).toMatchObject({ limit: 5, mode: 'slow' })
    await press('Reset')
    expect(form.value).toMatchObject({ limit: 3, mode: 'slow' })
  })

  it('does not go back to an older read that answers after the one of Save', async () => {
    edit({ limit: 5 })
    let answer = () => {}
    engine.lateAnswer = new Promise((done) => {
      answer = done
    })
    await act(async () => void readAgainNow())
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    expect(notice()?.textContent).toContain('9')
    answer()
    await settle()
    expect(notice()?.textContent).toContain('9')
    await press('Use the saved value for limit')
    expect(form.value).toMatchObject({ limit: 9 })
  })

  it('reads again what Save dropped when its own read fails', async () => {
    edit({ limit: 5 })
    engine.lateAnswer = new Promise(() => {})
    engine.value = { ...engine.value, mode: 'slow' }
    await act(async () => void readAgainNow())
    engine.beforeRead = async () => {
      throw new Error('the engine did not answer')
    }
    await press('Save changes')
    expect(container.textContent).toContain('the engine did not answer')
    expect(form.value).toMatchObject({ limit: 5, mode: 'slow' })
  })

  it('does not ask again about a conflict that typing has settled', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    edit({ limit: 9 })
    leaveField()
    edit({ limit: 7 })
    expect(button('Save changes')?.disabled).toBe(false)
    await press('Save changes')
    expect(engine.value).toMatchObject({ limit: 7 })
  })

  it('still asks when typing only passes the saved value', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    edit({ limit: 9 })
    edit({ limit: 95 })
    expect(notice()?.textContent).toContain('95')
    expect(button('Save changes')?.disabled).toBe(true)
  })

  it('does not write what an overtaken read would put back', async () => {
    edit({ limit: 5 })
    let answer = () => {}
    engine.lateAnswer = new Promise((done) => {
      answer = done
    })
    await press('Save changes')
    engine.value = { ...engine.value, mode: 'slow' }
    await readAgain()
    answer()
    await settle()
    await settle()
    expect(engine.value).toMatchObject({ limit: 5, mode: 'slow' })
  })

  it('gives up, and says so, when every read of Save is overtaken', async () => {
    edit({ limit: 5 })
    let times = 0
    const overtake = async () => {
      if (++times > 3) return
      await readAgainNow()
      engine.beforeRead = overtake
    }
    engine.beforeRead = overtake
    await press('Save changes')
    await settle()
    expect(engine.writes).toEqual([])
    expect(container.textContent).toContain('somebody else keeps changing')
    expect(form.value).toMatchObject({ limit: 5 })
  })

  it('does not take another window in front for leaving the field', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    edit({ limit: 9 })
    const field = container.querySelector('output')
    field?.setAttribute('tabindex', '0')
    field?.focus()
    leaveField()
    edit({ limit: 95 })
    expect(notice()?.textContent).toContain('95')
  })

  it('reads once more when a later read answered before the one of Save', async () => {
    edit({ limit: 5 })
    let answer = () => {}
    engine.lateAnswer = new Promise((done) => {
      answer = done
    })
    engine.value = { ...engine.value, limit: 7 }
    await press('Save changes')
    engine.value = { ...engine.value, limit: 9 }
    await readAgain()
    answer()
    await settle()
    await settle()
    expect(engine.writes).toEqual([])
    expect(notice()?.textContent).toContain('9')
    expect(notice()?.textContent).not.toContain('7')
  })

  it('keeps the form when reading the entry again fails', async () => {
    edit({ limit: 5 })
    engine.failRead = true
    await readAgain()
    expect(form.value).toMatchObject({ limit: 5 })
    expect(button('Save changes')?.disabled).toBe(false)
  })

  it('shows a value that went back to what the page had read first', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    // Save reads past the query cache, which still holds 3.
    await press('Save changes')
    expect(notice()?.textContent).toContain('9')
    engine.value = { ...engine.value, limit: 3 }
    await readAgain()
    expect(notice()?.textContent).toContain('3')
    expect(notice()?.textContent).not.toContain('9')
  })

  it('moves the keyboard on to Save after the last choice', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, limit: 9 }
    await press('Save changes')
    button('Keep your value for limit')?.focus()
    await press('Keep your value for limit')
    await act(
      async () => void (await new Promise((r) => requestAnimationFrame(r))),
    )
    expect(document.activeElement).toBe(button('Save changes'))
  })

  it('does not take its own write for a change from elsewhere', async () => {
    edit({ limit: 5 })
    engine.beforeWrite = () => editNow({ limit: 6 })
    await press('Save changes')
    await readAgain()
    expect(engine.value).toMatchObject({ limit: 5 })
    expect(form.value).toMatchObject({ limit: 6 })
    expect(notice()).toBeNull()
  })

  it('does not print a secret', async () => {
    edit({ api_key: 'mine' })
    engine.value = { ...engine.value, api_key: 'theirs' }
    await press('Save changes')
    expect(notice()?.textContent).toContain('api_key')
    expect(notice()?.textContent).toContain('Hidden')
    expect(notice()?.textContent).not.toMatch(/mine|theirs/)
  })

  it('keeps the edits when a newer value is read while the form is open', async () => {
    edit({ limit: 5 })
    engine.value = { ...engine.value, mode: 'slow' }
    await readAgain()
    expect(form.value).toMatchObject({ limit: 5, mode: 'slow' })
    await press('Reset')
    expect(form.value).toMatchObject({ limit: 3, mode: 'slow' })
  })

  it('keeps what is typed while the save runs', async () => {
    edit({ limit: 5 })
    engine.beforeWrite = () => editNow({ mode: 'typed' })
    await press('Save changes')
    expect(engine.value).toMatchObject({ limit: 5, mode: 'fast' })
    expect(form.value).toMatchObject({ limit: 5, mode: 'typed' })
    expect(button('Save changes')?.disabled).toBe(false)
  })

  it('merges once more when somebody saves between its read and its write', async () => {
    engine.compares = true
    edit({ limit: 5 })
    let others = 1
    engine.beforeWrite = () => {
      if (others-- > 0) engine.value = { ...engine.value, mode: 'slow' }
    }
    await press('Save changes')
    expect(engine.value).toMatchObject({ limit: 5, mode: 'slow' })
    expect(form.value).toMatchObject({ limit: 5, mode: 'slow' })
  })

  it('asks when that save changed the same setting', async () => {
    engine.compares = true
    edit({ limit: 5 })
    engine.beforeWrite = () => {
      engine.value = { ...engine.value, limit: 9 }
    }
    await press('Save changes')
    expect(engine.value).toMatchObject({ limit: 9 })
    expect(notice()?.textContent).toContain('9')
  })

  describe.each([
    ['ignores the comparison', false],
    ['cannot pass it on', true],
  ])('on an engine that %s', (_, unsupported) => {
    /** Somebody saves right before this form writes. */
    const otherSaves = (patch: Record<string, unknown>) => {
      engine.beforeWrite = () => {
        engine.beforeWrite = undefined
        engine.value = { ...engine.value, ...patch }
      }
    }
    beforeEach(() => {
      engine.unsupported = unsupported
    })

    it('says so and has the other change in the form again', async () => {
      edit({ limit: 5 })
      otherSaves({ mode: 'slow' })
      await press('Save changes')
      await readAgain()
      expect(container.textContent).toContain(
        'over a change from somewhere else. It is back in the form',
      )
      expect(container.textContent).not.toContain('Replaced:')
      expect(form.value).toMatchObject({ limit: 5, mode: 'slow' })
      await press('Save changes')
      expect(engine.value).toMatchObject({ limit: 5, mode: 'slow' })
      expect(engine.writes).toHaveLength(2)
    })

    it('names the setting it replaced, without a secret', async () => {
      edit({ limit: 5, api_key: 'mine' })
      otherSaves({ limit: 9, api_key: 'theirs' })
      await press('Save changes')
      await readAgain()
      expect(container.textContent).toContain(
        'Replaced: limit (9), api_key (Hidden).',
      )
      expect(container.textContent).not.toContain('back in the form')
      expect(form.value).toMatchObject({ limit: 5, api_key: 'mine' })
    })

    it('keeps what was typed while the save ran on top of it', async () => {
      edit({ limit: 5 })
      engine.beforeWrite = () => {
        engine.beforeWrite = undefined
        engine.value = { ...engine.value, limit: 9, mode: 'slow' }
        // Back to what it was when the save read it.
        editNow({ limit: 3 })
      }
      await press('Save changes')
      expect(form.value).toMatchObject({ limit: 3, mode: 'slow' })
      expect(container.textContent).toContain(
        'Part of it is back in the form: save again to keep it. Replaced: limit (9).',
      )
    })

    it('stops saying so once the change is taken out of the form', async () => {
      edit({ limit: 5 })
      otherSaves({ mode: 'slow' })
      await press('Save changes')
      expect(container.textContent).toContain('back in the form')
      edit({ mode: 'fast' })
      await vi.waitFor(() =>
        expect(container.textContent).not.toContain('back in the form'),
      )
      edit({ limit: 6 })
      await settle()
      expect(container.textContent).toContain('Unsaved changes')
      expect(container.textContent).not.toContain('back in the form')
    })

    it('says nothing when both saved the same', async () => {
      edit({ limit: 5 })
      otherSaves({ limit: 5 })
      await press('Save changes')
      expect(container.textContent).not.toContain('somewhere else')
      expect(form.value).toMatchObject({ limit: 5 })
    })
  })

  it('saves without the comparison where the engine cannot pass it on', async () => {
    engine.unsupported = true
    edit({ limit: 5 })
    await press('Save changes')
    expect(engine.value).toMatchObject({ limit: 5 })
  })

  it('gives up, and says so, when others are always faster', async () => {
    engine.compares = true
    edit({ limit: 5 })
    let n = 0
    engine.beforeWrite = () => {
      engine.value = { ...engine.value, mode: `other ${++n}` }
    }
    await press('Save changes')
    expect(n).toBe(3)
    expect(engine.writes).toEqual([])
    expect(container.textContent).toContain('somebody else keeps changing')
    expect(form.value).toMatchObject({ limit: 5 })
  })

  it('writes nothing when the entry cannot be read again', async () => {
    edit({ limit: 5 })
    engine.failRead = true
    await press('Save changes')
    expect(engine.writes).toEqual([])
    expect(container.textContent).toContain('the engine did not answer')
    expect(form.value).toMatchObject({ limit: 5 })
  })
})
