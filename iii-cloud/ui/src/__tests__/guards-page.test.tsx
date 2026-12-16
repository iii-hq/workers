// A panel that throws is replaced by a plain notice; the rest of the page keeps working.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { board, el, flush, usePage } from './util'

usePage()
const boom = vi.hoisted(() => ({ on: '' }))

vi.mock('../OverviewPanels', async (orig) => ({
  ...(await orig<typeof import('../OverviewPanels')>()),
  DataList: () => {
    if (boom.on === 'panel') throw new Error('boom')
    return <p>data panel</p>
  },
}))
vi.mock('../Manage', async (orig) => {
  const real = await orig<typeof import('../Manage')>()
  return {
    ...real,
    ManageArea: (p: Parameters<typeof real.ManageArea>[0]) => {
      if (boom.on === 'page') throw new Error('boom')
      return real.ManageArea(p)
    },
  }
})

afterEach(() => {
  boom.on = ''
})

const mounted = async () => {
  const quiet = vi.spyOn(console, 'error').mockImplementation(() => undefined)
  await board('manage-home')
  await flush()
  await flush()
  quiet.mockRestore()
}

describe('page guards', () => {
  it('one panel throws: its own notice, and the rest of the environment page still renders', async () => {
    boom.on = 'panel'
    await mounted()
    expect(el.textContent).toContain("Data can't be shown")
    expect(el.textContent).not.toContain('This part of the page')
    expect(el.textContent).toContain('Deployments')
  })

  it('a whole area throws: the header stays and the page says so', async () => {
    boom.on = 'page'
    await mounted()
    expect(el.textContent).toContain("This part of the page can't be shown")
    expect(el.querySelector('header')?.textContent).toContain('iii cloud')
  })
})
