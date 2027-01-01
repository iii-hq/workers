// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetFoundIconsForTests } from '@/lib/backend/project-found-icon'
import {
  type ProjectIconValue,
  resetProjectPicturesForTests,
} from '@/lib/backend/project-icon'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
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
  resetFoundIconsForTests()
  engine.call.mockReset()
  engine.call.mockResolvedValue({ version: 'v1', data: PNG })
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

const draw = (node: ReactNode) => act(async () => root.render(node))
const project = (icon?: ProjectIconValue) => ({
  id: 'prj_1',
  name: 'acme-web',
  folders: ['/work/acme'],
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
    expect(host.firstElementChild?.classList).toContain('mt-1')
    const mark = host.querySelector('[data-project-icon="letters"]')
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

  it('asks again when it went to another picture and back meanwhile', async () => {
    vi.useFakeTimers()
    try {
      let answer: (value: unknown) => void = () => {}
      engine.call.mockReturnValueOnce(
        new Promise((resolve) => {
          answer = resolve
        }),
      )
      const at = (version: string) => (
        <ProjectIcon project={project({ kind: 'picture', version })} />
      )
      await draw(at('v1'))
      // The harness has v2 when it answers, and v1 again after that.
      await act(async () => answer({ version: 'v2', data: PNG }))
      expect(letters()).toHaveLength(1)
      await act(() => vi.advanceTimersByTimeAsync(2_000))
      expect(pictures()).toHaveLength(1)
      await act(() => vi.advanceTimersByTimeAsync(300_000))
      expect(engine.call).toHaveBeenCalledTimes(2)
    } finally {
      vi.useRealTimers()
    }
  })

  it('stops asking for one that is gone, also while another is shown', async () => {
    vi.useFakeTimers()
    try {
      const icon = { kind: 'picture', version: 'v1' } as const
      const other = <ProjectIcon project={{ ...project(icon), id: 'prj_2' }} />
      await draw(other)
      expect(pictures()).toHaveLength(1)
      // Deleted while it's waited for, and still on screen for a moment.
      engine.call
        .mockRejectedValueOnce(new Error('starting'))
        .mockRejectedValueOnce(
          new Error('{"code":"not_found","message":"no project"}'),
        )
      await draw(
        <>
          {other}
          <ProjectIcon project={project(icon)} />
        </>,
      )
      await act(() => vi.advanceTimersByTimeAsync(300_000))
      expect(engine.call).toHaveBeenCalledTimes(3)
      // And not once more when it has left the screen.
      engine.call.mockRejectedValue(new Error('starting'))
      await draw(
        <>
          {other}
          <ProjectIcon project={{ ...project(icon), id: 'prj_3' }} />
        </>,
      )
      expect(engine.call).toHaveBeenCalledTimes(4)
      await draw(other)
      await act(() => vi.advanceTimersByTimeAsync(300_000))
      expect(engine.call).toHaveBeenCalledTimes(4)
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

describe('the icon in the repository', () => {
  const FOUND = { version: 'v1', data: PNG, path: '/work/acme/favicon.png' }

  /** Moves what is drawn on and off the screen. */
  function stubScreen() {
    const seen = new Set<(on: boolean) => void>()
    vi.stubGlobal(
      'IntersectionObserver',
      class {
        show: (on: boolean) => void
        constructor(done: (records: { isIntersecting: boolean }[]) => void) {
          this.show = (isIntersecting) => done([{ isIntersecting }])
        }
        observe() {
          seen.add(this.show)
        }
        disconnect() {
          seen.delete(this.show)
        }
      },
    )
    return (on: boolean) =>
      act(async () => {
        for (const show of [...seen]) show(on)
      })
  }

  it('shows letters, then the icon, asked for once by two places', async () => {
    setChatCapabilitiesForTests({ projectIcons: true })
    let answer: (value: unknown) => void = () => {}
    engine.call.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    await draw(
      <>
        <ProjectIcon project={project()} />
        <ProjectIcon project={project()} />
      </>,
    )
    expect(letters()).toEqual(['AW', 'AW'])
    await act(async () => answer(FOUND))
    expect(letters()).toEqual([])
    expect(pictures()).toHaveLength(2)
    expect(engine.call.mock.calls).toEqual([
      ['shell::workspace::icon', { folders: ['/work/acme'] }],
    ])
  })

  it('has the one for a dark theme beside it, and the theme shows one', async () => {
    setChatCapabilitiesForTests({ projectIcons: true })
    const DARK = 'data:image/png;base64,AAAA'
    engine.call.mockResolvedValue({ ...FOUND, dark: DARK })
    await draw(<ProjectIcon project={project()} />)
    const [light, dark] = pictures()
    expect(light.getAttribute('src')).toBe(PNG)
    expect(light.classList).toContain('dark:hidden')
    expect(dark.getAttribute('src')).toBe(DARK)
    expect(dark.classList).toContain('hidden')
    expect(dark.classList).toContain('dark:block')

    // The only one there is stands for both.
    resetFoundIconsForTests()
    engine.call.mockResolvedValue(FOUND)
    await draw(<ProjectIcon key="again" project={project()} />)
    expect(pictures()).toHaveLength(1)
    expect(pictures()[0].classList).not.toContain('dark:hidden')
  })

  it.each([
    [
      'a white logo a dark ground in the light theme',
      255,
      'dark',
      'bg-neutral-900',
    ],
    [
      'a black logo a light ground in the dark theme',
      0,
      'light',
      'dark:bg-white',
    ],
  ])('gives %s', async (_, colour, ground, className) => {
    setChatCapabilitiesForTests({ projectIcons: true })
    engine.call.mockResolvedValue(FOUND)
    // Half of it is see-through, the other half has the one colour.
    const data = Array.from({ length: 24 * 24 }, (_, at) =>
      at % 2 ? [0, 0, 0, 0] : [colour, colour, colour, 255],
    ).flat()
    const canvas = vi
      .spyOn(HTMLCanvasElement.prototype, 'getContext')
      .mockReturnValue({
        drawImage: () => {},
        getImageData: () => ({ data }),
      } as never)
    await draw(<ProjectIcon project={project()} />)
    await act(async () => pictures()[0].dispatchEvent(new Event('load')))
    canvas.mockRestore()
    expect(pictures()[0].dataset.ground).toBe(ground)
    expect(pictures()[0].classList).toContain(className)
  })

  it('is asked for once the engine has the function', async () => {
    engine.call.mockResolvedValue(FOUND)
    await draw(<ProjectIcon project={project()} />)
    expect(engine.call).not.toHaveBeenCalled()
    await act(async () => setChatCapabilitiesForTests({ projectIcons: true }))
    expect(pictures()).toHaveLength(1)
  })

  it.each([
    [{ kind: 'emoji', emoji: '🦆' }],
    [{ kind: 'letters', text: 'X' }],
    [{ kind: 'folder' }],
  ] as [ProjectIconValue][])(
    'is not looked for when a person chose %j',
    async (icon) => {
      setChatCapabilitiesForTests({ projectIcons: true })
      await draw(<ProjectIcon project={project(icon)} />)
      expect(engine.call).not.toHaveBeenCalled()
    },
  )

  it('stays letters without one, and for one the browser can’t draw', async () => {
    setChatCapabilitiesForTests({ projectIcons: true })
    engine.call.mockResolvedValue({ version: null, data: null, path: null })
    await draw(<ProjectIcon project={project()} />)
    expect(letters()).toEqual(['AW'])

    resetFoundIconsForTests()
    engine.call.mockResolvedValue(FOUND)
    await draw(<ProjectIcon key="again" project={project()} />)
    await act(async () => {
      pictures()[0].dispatchEvent(new Event('error'))
    })
    expect(pictures()).toHaveLength(0)
    expect(letters()).toEqual(['AW'])
  })

  it('is asked for on screen, and ten minutes later when it shows up again', async () => {
    setChatCapabilitiesForTests({ projectIcons: true })
    engine.call.mockResolvedValue(FOUND)
    const now = vi.spyOn(Date, 'now').mockReturnValue(1_000)
    try {
      const show = stubScreen()
      await draw(<ProjectIcon project={project()} />)
      await show(false)
      expect(engine.call).not.toHaveBeenCalled()
      await show(true)
      await show(true)
      expect(engine.call).toHaveBeenCalledTimes(1)
      now.mockReturnValue(1_000 + 10 * 60_000)
      expect(engine.call).toHaveBeenCalledTimes(1)
      await show(false)
      await show(true)
      expect(engine.call).toHaveBeenCalledTimes(2)
      expect(pictures()).toHaveLength(1)
    } finally {
      now.mockRestore()
    }
  })
})
