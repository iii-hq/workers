// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  type ProjectIconValue,
  resetProjectPicturesForTests,
} from '@/lib/backend/project-icon'
import { ProjectIcon, ProjectIconGlyph } from './ProjectIcon'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const engine = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => engine }))

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=='
let root: Root
let host: HTMLElement

beforeEach(() => {
  resetProjectPicturesForTests()
  engine.call.mockReset()
  engine.call.mockResolvedValue({ version: 'v1', data: PNG })
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const draw = (node: ReactNode) => act(async () => root.render(node))
const project = (icon?: ProjectIconValue) => ({
  id: 'prj_1',
  name: 'acme-web',
  color: 'teal' as const,
  icon,
})
const folders = () => host.querySelectorAll('[data-project-color="teal"]')
const letters = () =>
  [...host.querySelectorAll('[data-project-icon="letters"]')].map(
    (mark) => mark.textContent,
  )
const pictures = () => host.querySelectorAll('img')

describe('ProjectIcon', () => {
  it("is letters from the name, in the project's colour, without an icon", async () => {
    await draw(<ProjectIcon project={project()} className="mt-1" />)
    expect(letters()).toEqual(['AW'])
    const mark = host.querySelector('[data-project-icon="letters"]')
    expect(mark?.classList).toContain('mt-1')
    expect(mark?.getAttribute('aria-hidden')).toBe('true')
    expect(
      host
        .querySelector<SVGElement>('.project-letters')
        ?.style.getPropertyValue('--project-letters'),
    ).toBe('var(--color-project-teal-bottom)')
    expect(engine.call).not.toHaveBeenCalled()
  })

  it('draws the letters a person chose', async () => {
    await draw(
      <ProjectIcon project={project({ kind: 'letters', text: 'X' })} />,
    )
    expect(letters()).toEqual(['X'])
  })

  it('is the coloured folder where a person chose it', async () => {
    await draw(
      <ProjectIcon project={project({ kind: 'folder' })} className="mt-1" />,
    )
    expect(folders()).toHaveLength(1)
    expect(folders()[0].classList).toContain('mt-1')
    expect(letters()).toEqual([])
  })

  it('draws an emoji', async () => {
    await draw(
      <ProjectIcon project={project({ kind: 'emoji', emoji: '🦆' })} />,
    )
    expect(host.textContent).toBe('🦆')
    expect(folders()).toHaveLength(0)
  })

  it("draws a symbol in the project's colour", async () => {
    await draw(
      <ProjectIcon project={project({ kind: 'symbol', name: 'git-branch' })} />,
    )
    expect(host.querySelector('[data-iii-icon="git-branch"]')).not.toBeNull()
    expect(
      host
        .querySelector<HTMLElement>('.project-symbol')
        ?.style.getPropertyValue('--project-symbol'),
    ).toBe('var(--color-project-teal-bottom)')
  })

  it("is letters for a symbol this console doesn't know", async () => {
    await draw(
      <ProjectIcon project={project({ kind: 'symbol', name: 'no-such' })} />,
    )
    expect(letters()).toEqual(['AW'])
  })

  it('shows letters, then the picture, asked for once by two places', async () => {
    let answer: (value: unknown) => void = () => {}
    engine.call.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const icon = { kind: 'picture', version: 'v1' } as const
    await draw(
      <>
        <ProjectIcon project={project(icon)} />
        <ProjectIcon project={project(icon)} />
      </>,
    )
    expect(letters()).toEqual(['AW', 'AW'])
    await act(async () => answer({ version: 'v1', data: PNG }))
    expect(letters()).toEqual([])
    expect([...pictures()].map((img) => img.getAttribute('src'))).toEqual([
      PNG,
      PNG,
    ])
    expect(engine.call).toHaveBeenCalledTimes(1)

    engine.call.mockResolvedValue({ version: 'v2', data: `${PNG}` })
    await draw(
      <ProjectIcon project={project({ kind: 'picture', version: 'v2' })} />,
    )
    expect(engine.call).toHaveBeenCalledTimes(2)
  })

  it('asks for a picture only once it is on screen', async () => {
    let show: (on: boolean) => void = () => {}
    vi.stubGlobal(
      'IntersectionObserver',
      class {
        constructor(done: (records: { isIntersecting: boolean }[]) => void) {
          show = (isIntersecting) => done([{ isIntersecting }])
        }
        observe() {}
        disconnect() {}
      },
    )
    await draw(
      <ProjectIcon project={project({ kind: 'picture', version: 'v1' })} />,
    )
    await act(async () => show(false))
    expect(engine.call).not.toHaveBeenCalled()
    await act(async () => show(true))
    expect(pictures()).toHaveLength(1)
  })

  it('gets the picture by itself once the harness is back', async () => {
    vi.useFakeTimers()
    try {
      engine.call
        .mockRejectedValueOnce(new Error('starting'))
        .mockRejectedValueOnce(new Error('starting'))
      const icon = { kind: 'picture', version: 'v1' } as const
      await draw(<ProjectIcon project={project(icon)} />)
      // One that shows up meanwhile doesn't ask on top.
      await draw(
        <>
          <ProjectIcon project={project(icon)} />
          <ProjectIcon project={project(icon)} />
        </>,
      )
      expect(engine.call).toHaveBeenCalledTimes(1)
      await act(() => vi.advanceTimersByTimeAsync(2_000))
      expect(letters()).toHaveLength(2)
      await act(() => vi.advanceTimersByTimeAsync(4_000))
      expect(pictures()).toHaveLength(2)
      expect(engine.call).toHaveBeenCalledTimes(3)
    } finally {
      vi.useRealTimers()
    }
  })

  it('stops asking when nobody shows it any more', async () => {
    vi.useFakeTimers()
    try {
      engine.call.mockRejectedValue(new Error('gone'))
      await draw(
        <ProjectIcon project={project({ kind: 'picture', version: 'v1' })} />,
      )
      await draw(null)
      await act(() => vi.advanceTimersByTimeAsync(300_000))
      expect(engine.call).toHaveBeenCalledTimes(1)
    } finally {
      vi.useRealTimers()
    }
  })

  it('stays letters when the picture fails', async () => {
    engine.call.mockRejectedValue(new Error('gone'))
    await draw(
      <ProjectIcon project={project({ kind: 'picture', version: 'v1' })} />,
    )
    expect(letters()).toEqual(['AW'])
    // Bytes that are no picture after all.
    await draw(
      <ProjectIconGlyph
        icon={{ kind: 'picture', data: PNG }}
        name="acme"
        color="teal"
      />,
    )
    await act(async () => {
      pictures()[0].dispatchEvent(new Event('error'))
    })
    expect(pictures()).toHaveLength(0)
    expect(letters()).toEqual(['AE'])
  })
})
