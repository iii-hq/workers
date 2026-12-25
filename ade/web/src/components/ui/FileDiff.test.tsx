// @vitest-environment jsdom

import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { readDiffPrefs, writeDiffPrefs } from '@iii-workers/editor-prefs'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  FileDiff,
  type FileDiffProps,
  resolveFileDiffEditState,
} from './FileDiff'

const { renderedProps } = vi.hoisted(() => ({
  renderedProps: [] as Array<Record<string, unknown>>,
}))

vi.mock('@pierre/diffs/react', () => ({
  EditProvider: ({ children }: { children?: React.ReactNode }) => (
    <div data-edit-provider="true">{children}</div>
  ),
  FileDiff: (props: Record<string, unknown>) => {
    renderedProps.push(props)
    return <div data-edit={String(props.edit)} />
  },
}))

vi.mock('@/hooks/use-theme', () => ({
  useTheme: () => ['dark', vi.fn()],
}))

const SOURCE = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), 'FileDiff.tsx'),
  'utf8',
)
const oldFile = { name: 'app.ts', contents: 'const value = 1\n' }
const newFile = { name: 'app.ts', contents: 'const value = 2\n' }

const cacheKey = (props: Record<string, unknown>) =>
  (props.fileDiff as { cacheKey?: string }).cacheKey

beforeEach(() => {
  renderedProps.length = 0
})

const contextFixtures: Array<() => void> = []

afterEach(() => {
  for (const cleanup of contextFixtures.splice(0)) cleanup()
  document.body.replaceChildren()
})

function contextFixture() {
  const review = document.createElement('section')
  review.tabIndex = -1
  review.setAttribute('aria-label', 'Review pending changes')
  const host = document.createElement('div')
  review.append(host)
  document.body.append(review)
  const shadow = host.attachShadow({ mode: 'open' })

  renderToStaticMarkup(
    <FileDiff
      oldFile={oldFile}
      newFile={newFile}
      contextExpansionFocusFallback={{ current: review }}
    />,
  )
  const options = renderedProps.at(-1)?.options
  if (
    !options ||
    typeof options !== 'object' ||
    !('onPostRender' in options) ||
    typeof options.onPostRender !== 'function'
  )
    throw new Error('The renderer must receive a post-render hook')
  const hook = options.onPostRender
  const render = (phase = 'update') => hook(host, undefined, phase)
  contextFixtures.push(() => render('unmount'))

  const action = (hunk = '0', direction = 'down', all = false) => {
    const group = document.createElement('div')
    group.setAttribute('data-expand-index', hunk)
    for (const gutter of [true, false]) {
      const wrapper = document.createElement('div')
      if (gutter) wrapper.setAttribute('data-gutter', '')
      const control = document.createElement('div')
      control.setAttribute('data-expand-button', '')
      if (direction !== 'both')
        control.setAttribute(`data-expand-${direction}`, '')
      if (all) control.setAttribute('data-expand-all-button', '')
      wrapper.append(control)
      group.append(wrapper)
    }
    shadow.append(group)
    return group
  }
  const button = (group: HTMLElement) => {
    const control = group.querySelector<HTMLButtonElement>('button')
    if (!control) throw new Error('The expander must be a native button')
    return control
  }
  return { review, host, shadow, render, action, button }
}

describe('FileDiff', () => {
  it('returns focus to the existing review when its focused context action disappears', () => {
    const fixture = contextFixture()
    const group = fixture.action()
    fixture.render('mount')
    const control = fixture.button(group)
    control.focus()
    control.click()
    group.remove()
    const focus = vi.spyOn(fixture.review, 'focus')

    fixture.render()

    expect(document.activeElement).toBe(fixture.review)
    expect(focus).toHaveBeenCalledExactlyOnceWith({ preventScroll: true })
    expect(fixture.review.tabIndex).toBe(-1)
  })

  it('retains the same hunk, direction and action after the renderer replaces its focused button', () => {
    const fixture = contextFixture()
    const group = fixture.action('2', 'up', true)
    fixture.render('mount')
    const control = fixture.button(group)
    control.focus()
    control.click()
    group.remove()
    fixture.action('1', 'up', true)
    fixture.action('2', 'down', true)
    fixture.action('2', 'up', false)
    const equivalent = fixture.action('2', 'up', true)

    fixture.render()

    expect(fixture.shadow.activeElement).toBe(fixture.button(equivalent))
    expect(document.activeElement).toBe(fixture.host)
    expect(fixture.shadow.querySelectorAll('button')).toHaveLength(4)
  })

  it.each(['unfocused-button', 'decorative-control'])(
    'does not move focus after a %s expands context',
    (target) => {
      const fixture = contextFixture()
      const group = fixture.action()
      fixture.render('mount')
      fixture.review.focus()
      const control =
        target === 'unfocused-button'
          ? fixture.button(group)
          : group.querySelector<HTMLElement>('[aria-hidden="true"]')
      if (!control) throw new Error('The physical control must exist')
      control.click()
      group.remove()
      const focus = vi.spyOn(fixture.review, 'focus')

      fixture.render()

      expect(document.activeElement).toBe(fixture.review)
      expect(focus).not.toHaveBeenCalled()
    },
  )

  it.each(['inside', 'outside'])(
    'does not replace newer %s focus while context is rerendered',
    (location) => {
      const fixture = contextFixture()
      const group = fixture.action()
      fixture.render('mount')
      const control = fixture.button(group)
      control.focus()
      control.click()
      group.remove()
      const newer = document.createElement('button')
      ;(location === 'inside' ? fixture.shadow : document.body).append(newer)
      newer.focus()

      fixture.render()

      expect(
        location === 'inside'
          ? fixture.shadow.activeElement
          : document.activeElement,
      ).toBe(newer)
    },
  )

  it('consumes a recovery once and leaves a surviving focused button alone', () => {
    const fixture = contextFixture()
    const group = fixture.action()
    fixture.render('mount')
    const control = fixture.button(group)
    control.focus()
    control.click()
    const focus = vi.spyOn(fixture.review, 'focus')
    fixture.render()
    expect(fixture.shadow.activeElement).toBe(control)
    expect(focus).not.toHaveBeenCalled()

    group.remove()
    fixture.render()
    expect(focus).not.toHaveBeenCalled()

    const next = fixture.action()
    fixture.render()
    fixture.button(next).focus()
    fixture.button(next).click()
    next.remove()
    fixture.render()
    expect(document.activeElement).toBe(fixture.review)
    fixture.review.blur()
    fixture.render()
    expect(focus).toHaveBeenCalledTimes(1)
  })

  it('cleans pending recovery and its click listener on unmount', () => {
    const fixture = contextFixture()
    const group = fixture.action()
    fixture.render('mount')
    const control = fixture.button(group)
    control.focus()
    control.click()
    fixture.render('unmount')
    control.click()
    group.remove()
    const focus = vi.spyOn(fixture.review, 'focus')

    fixture.render()

    expect(focus).not.toHaveBeenCalled()
  })

  it('reports the requested editor lifecycle without treating read-only as loading', () => {
    expect(resolveFileDiffEditState(false, false, false)).toBeNull()
    expect(resolveFileDiffEditState(true, false, false)).toBe('loading')
    expect(resolveFileDiffEditState(true, true, false)).toBe('ready')
    expect(resolveFileDiffEditState(true, false, true)).toBe('error')
  })

  it('preserves the read-only default and existing diff options', () => {
    const html = renderToStaticMarkup(
      <FileDiff
        oldFile={oldFile}
        newFile={newFile}
        diffStyle="split"
        ignoreWhitespace
      />,
    )

    expect(html).toContain('data-edit="false"')
    expect(html).not.toContain('data-edit-provider')
    expect(html).not.toContain('Loading inline editor')
    expect(renderedProps).toHaveLength(1)
    expect(renderedProps[0]).toMatchObject({
      fileDiff: {
        name: 'app.ts',
        deletionLines: [oldFile.contents],
        additionLines: [newFile.contents],
      },
      edit: false,
      editorOptions: undefined,
      options: {
        diffStyle: 'split',
        parseDiffOptions: { ignoreWhitespace: true },
        themeType: 'dark',
      },
    })
  })

  it('keys a read-only diff on its text so changed contents render again', () => {
    renderToStaticMarkup(<FileDiff oldFile={oldFile} newFile={newFile} />)
    renderToStaticMarkup(
      <FileDiff
        oldFile={oldFile}
        newFile={{ ...newFile, contents: 'const value = 3\n' }}
      />,
    )

    const keys = renderedProps.map(cacheKey)
    expect(keys[0]).toBeDefined()
    expect(keys[0]).not.toBe(keys[1])

    // Also where a file holds what could stand between two texts.
    const sides = (before: string, after: string) => {
      renderToStaticMarkup(
        <FileDiff
          oldFile={{ name: 'a', contents: before }}
          newFile={{ name: 'n', contents: after }}
        />,
      )
      return cacheKey(renderedProps[renderedProps.length - 1])
    }
    expect(sides('p\0n', 'c')).not.toBe(sides('p', 'n\0c'))
  })

  it('hands the renderer the same inputs when a parent re-renders with equal values', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const root = createRoot(document.createElement('div'))
    const render = (ignoreWhitespace: boolean) =>
      act(async () =>
        root.render(
          <FileDiff
            oldFile={{ ...oldFile }}
            newFile={{ ...newFile }}
            ignoreWhitespace={ignoreWhitespace}
          />,
        ),
      )

    await render(false)
    await render(false)
    const [first, second] = renderedProps
    // Equal values reuse the diff there is.
    expect(second.fileDiff).toBe(first.fileDiff)
    expect(second.options).toBe(first.options)

    await render(true)
    const third = renderedProps[2] as { options: Record<string, unknown> }
    expect(third.options).not.toBe(first.options)
    expect(third.options.parseDiffOptions).toEqual({ ignoreWhitespace: true })
    // Pierre draws one key once: with the same one, hidden whitespace stayed.
    expect(cacheKey(renderedProps[2])).not.toBe(cacheKey(first))

    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  })

  it('follows the settings, where the page passes nothing', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const place = document.createElement('div')
    const root = createRoot(place)
    const spaced = { ...newFile, contents: 'const value  = 1\n' }
    const render = (props: Partial<FileDiffProps>) =>
      act(async () =>
        root.render(<FileDiff oldFile={oldFile} newFile={spaced} {...props} />),
      )
    await render({})
    expect(renderedProps.at(-1)).toMatchObject({
      options: { diffStyle: 'unified' },
      fileDiff: { hunks: [{ additionLines: 1 }] },
    })

    // An open diff changes at once, and offers the way back.
    await act(async () => {
      writeDiffPrefs({ diffLayout: 'split', diffIgnoreWhitespace: true })
    })
    expect(renderedProps.at(-1)).toMatchObject({
      options: { diffStyle: 'split' },
      fileDiff: { hunks: [] },
    })
    expect(place.textContent).toContain('Only whitespace changed.')
    await act(async () => place.querySelector('button')?.click())
    expect(renderedProps.at(-1)).toMatchObject({
      fileDiff: { hunks: [{ additionLines: 1 }] },
    })
    expect(readDiffPrefs().diffIgnoreWhitespace).toBe(true)

    // Shown for that file only, and only until the setting is switched.
    await render({ newFile: { ...spaced, name: 'other.ts' } })
    expect(place.textContent).toContain('Only whitespace changed.')
    await render({})
    await act(async () => {
      writeDiffPrefs({ diffIgnoreWhitespace: false })
    })
    await act(async () => {
      writeDiffPrefs({ diffIgnoreWhitespace: true })
    })
    expect(place.textContent).toContain('Only whitespace changed.')

    // What a page passes counts for its diff, without a button beside it.
    await render({ diffStyle: 'unified', ignoreWhitespace: true })
    expect(renderedProps.at(-1)).toMatchObject({
      options: { diffStyle: 'unified' },
      fileDiff: { hunks: [] },
    })
    expect(place.querySelector('button')).toBeNull()

    await act(async () => root.unmount())
    localStorage.clear()
    vi.unstubAllGlobals()
  })

  it('stacks a new or a deleted file, whatever is chosen', () => {
    renderToStaticMarkup(
      <FileDiff
        oldFile={{ ...oldFile, contents: '' }}
        newFile={newFile}
        diffStyle="split"
      />,
    )
    expect(renderedProps[0]).toMatchObject({
      options: { diffStyle: 'unified' },
    })
  })

  it('stacks a split diff where its place is narrow, and splits it again', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    let resized = () => {}
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(callback: () => void) {
          resized = callback
        }
        observe() {}
        disconnect() {}
      },
    )
    const root = createRoot(document.createElement('div'))
    await act(async () =>
      root.render(
        <FileDiff oldFile={oldFile} newFile={newFile} diffStyle="split" />,
      ),
    )
    const lastOptions = () =>
      renderedProps[renderedProps.length - 1].options as {
        diffStyle: string
        onPostRender(place: HTMLElement, instance: null, phase: string): void
      }
    const container = document.createElement('div')
    const atWidth = async (width: number) => {
      container.getBoundingClientRect = () => ({ width }) as DOMRect
      await act(async () => resized())
      return lastOptions().diffStyle
    }
    container.getBoundingClientRect = () => ({ width: 500 }) as DOMRect
    const { onPostRender } = lastOptions()
    container.attachShadow({ mode: 'open' })
    await act(async () => onPostRender(container, null, 'mount'))
    expect(renderedProps.at(-1)).toMatchObject({
      options: { diffStyle: 'unified' },
    })
    expect(await atWidth(650)).toBe('unified') // a scrollbar's width is no reason
    expect(await atWidth(700)).toBe('split')
    expect(await atWidth(0)).toBe('split') // hidden: nothing to go by
    expect(await atWidth(639)).toBe('unified')

    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  })

  it('says that only the line ends changed', () => {
    const html = renderToStaticMarkup(
      <FileDiff
        oldFile={oldFile}
        newFile={{ ...oldFile, contents: 'const value = 1\r\n' }}
      />,
    )
    expect(html).toContain('The line ends changed from LF to CRLF.')
    expect(
      renderToStaticMarkup(
        <FileDiff
          oldFile={{ ...oldFile, contents: 'a\nb\n' }}
          newFile={{ ...oldFile, contents: 'a\r\nb\n' }}
        />,
      ),
    ).toContain('In some lines only the line end changed.')
  })

  it('says when too much changed to mark words, and edits such a file above its diff', () => {
    const rewritten = (line: string) =>
      Array.from({ length: 11_000 }, (_, i) => `${line} ${i}\n`).join('')
    const sides = {
      oldFile: { name: 'app.ts', contents: rewritten('old') },
      newFile: { name: 'app.ts', contents: rewritten('new') },
    }
    const words = 'Too much changed to mark the changed words.'

    expect(renderToStaticMarkup(<FileDiff {...sides} />)).toContain(words)
    expect(renderedProps[0]).toMatchObject({
      options: { lineDiffType: 'none' },
    })
    // Nobody asked for words, or the file is folded: nothing to explain.
    expect(
      renderToStaticMarkup(<FileDiff {...sides} lineDiffType="none" />),
    ).not.toContain(words)
    expect(
      renderToStaticMarkup(<FileDiff {...sides} collapsed />),
    ).not.toContain(words)

    const editing = renderToStaticMarkup(<FileDiff {...sides} edit />)
    expect(editing).toContain('Edit the file here instead.')
    expect(editing).toContain('aria-label="Edit app.ts"')
    expect(editing).toContain('data-edit="false"')
    expect(editing).not.toContain('Loading inline editor')
  })

  it('says nothing of line ends where a coarse diff has the same line twice', () => {
    const reversed = Array.from({ length: 1503 }, (_, i) => `${i}\n`)
    const html = renderToStaticMarkup(
      <FileDiff
        oldFile={{ name: 'a.txt', contents: reversed.join('') }}
        newFile={{ name: 'a.txt', contents: [...reversed].reverse().join('') }}
      />,
    )
    expect(html).toContain('Too different to compare line by line.')
    expect(html).not.toContain('only the line end changed')
  })

  it('still says what it leaves out while it is edited', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const host = document.createElement('div')
    const root = createRoot(host)
    const windows = { ...oldFile, contents: 'const value = 1\r\n' }
    await act(async () =>
      root.render(<FileDiff oldFile={oldFile} newFile={windows} edit />),
    )
    await act(async () => {
      await import('@pierre/diffs/edit')
    })
    expect(renderedProps.at(-1)?.edit).toBe(true)
    expect(host.textContent).toContain('from LF to CRLF')
    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  })

  it('compares again what was typed above a large diff, once nobody types', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    vi.useFakeTimers()
    const host = document.body.appendChild(document.createElement('div'))
    const root = createRoot(host)
    const text = (line: string) =>
      Array.from({ length: 600 }, (_, i) => `${line} ${i}\n`).join('')
    const onChange = vi.fn()
    const render = (contents: string, collapsed = false) =>
      act(async () =>
        root.render(
          <FileDiff
            oldFile={{ name: 'app.ts', contents: text('old') }}
            newFile={{ name: 'app.ts', contents }}
            edit
            collapsed={collapsed}
            onChange={onChange}
          />,
        ),
      )
    await render(text('new'))
    const editor = () => host.querySelector('textarea') as HTMLTextAreaElement
    const shown = () =>
      (
        renderedProps[renderedProps.length - 1].fileDiff as {
          additionLines: string[]
        }
      ).additionLines.join('')
    // As the old file but for one line: quick to compare, were it given so.
    const typed = `${text('old')}resolved\n`
    await act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        'value',
      )?.set?.call(editor(), typed)
      editor().dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(onChange).toHaveBeenCalledWith(typed)
    expect(shown()).toBe(text('new'))
    const before = editor()
    await act(async () => vi.advanceTimersByTime(400))
    expect(shown()).toBe(typed)
    // The editor stays under the cursor.
    expect(editor()).toBe(before)
    expect(editor().value).toBe(typed)
    // Folded and opened again, both go on with it.
    await render(text('new'), true)
    await render(text('new'))
    expect([shown(), editor().value]).toEqual([typed, typed])
    // Another text from outside counts more than the draft.
    await render(text('other'))
    expect(shown()).toBe(text('other'))
    await act(async () => root.unmount())
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  it('leaves the shown diff alone when the editor writes into its own', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const root = createRoot(document.createElement('div'))
    const render = (edit: boolean) =>
      act(async () =>
        root.render(
          <FileDiff oldFile={oldFile} newFile={newFile} edit={edit} />,
        ),
      )
    const last = () => renderedProps[renderedProps.length - 1]
    await render(true)
    await act(async () => {
      await import('@pierre/diffs/edit')
    })
    expect(last().edit).toBe(true)
    const typed = last().fileDiff as { additionLines: string[] }
    typed.additionLines[0] = 'typed\n'

    await render(false)
    expect(last()).toMatchObject({
      edit: false,
      fileDiff: { additionLines: [newFile.contents] },
    })
    await act(async () => root.unmount())
    vi.unstubAllGlobals()
  })

  it('keeps the diff read-only while an explicitly requested editor loads', () => {
    const html = renderToStaticMarkup(
      <FileDiff oldFile={oldFile} newFile={newFile} edit onChange={vi.fn()} />,
    )

    expect(html).toContain('data-edit="false"')
    expect(html).toContain('role="status"')
    expect(html).toContain('Loading inline editor')
    expect(html).not.toContain('data-edit-provider')
  })

  it('loads Pierre editing only through the edit-gated dynamic import', () => {
    const guard = SOURCE.indexOf('if (!edit || EditorConstructor) return')
    const lazyImport = SOURCE.indexOf("import('@pierre/diffs/edit')")

    expect(guard).toBeGreaterThan(-1)
    expect(lazyImport).toBeGreaterThan(guard)
    expect(SOURCE).toContain(
      "import type { Editor, EditorOptions } from '@pierre/diffs/edit'",
    )
    expect(SOURCE).not.toMatch(
      /^import \{ Editor(?:, EditorOptions)? \} from '@pierre\/diffs\/edit'$/m,
    )
    expect(SOURCE).toContain('onEditStateChange?.(editState)')
  })
})
