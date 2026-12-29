// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { act, Activity, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  type FieldErrors,
  initialState,
  MAX_INPUT_BYTES,
  type Options,
  type ResizeResult,
  type State,
  StreamUnavailableError,
} from '../lib/resize'
import {
  focusFallsWithCall,
  ImageResizePage,
  ImageResizeView,
  type ImageResizeViewProps,
  useObjectUrl,
} from './index'
;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({
    children,
    variant,
    size: _size,
    asChild,
    ...props
  }: ComponentProps<'button'> & { variant?: string; size?: string; asChild?: boolean }) =>
    asChild ? (
      children
    ) : (
      <button data-variant={variant} {...props}>
        {children}
      </button>
    ),
  EmptyState: ({ title, description }: { title: string; description: string }) => (
    <div data-empty="">
      {title}|{description}
    </div>
  ),
  Eyebrow: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  ImageThumbnailButton: ({ children, title }: { children?: ReactNode; title: string }) => (
    <button type="button" aria-label={`View ${title}`}>
      {children}
    </button>
  ),
  ImageViewer: ({ title, description }: { title?: string; description?: string }) => (
    <figure data-viewer={title}>{description}</figure>
  ),
  Input: ({
    onChange,
    ...props
  }: { onChange?: (next: string) => void } & Omit<ComponentProps<'input'>, 'onChange'>) => (
    <input {...props} onChange={(event) => onChange?.(event.currentTarget.value)} />
  ),
  LiveRegion: ({ announcement }: { announcement: { text: string; urgency: string } | null }) =>
    announcement ? <output data-urgency={announcement.urgency}>{announcement.text}</output> : null,
  MetaRow: ({ items }: { items: { label: string; value: string; tone?: string }[] }) => (
    <dl>
      {items.map((item) => (
        <div key={item.label} data-tone={item.tone}>
          <dt>{item.label}</dt>
          <dd>{item.value}</dd>
        </div>
      ))}
    </dl>
  ),
  PageHeader: ({ title }: { title: string }) => <h1>{title}</h1>,
  PageMain: ({ children, className }: { children?: ReactNode; className?: string }) => (
    <main className={className}>{children}</main>
  ),
  PageShell: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Select: ({ value, placeholder }: { value?: string; placeholder?: string }) => (
    <div data-select={value ?? placeholder} />
  ),
  SettingsField: ({
    label,
    description,
    error,
    field,
    renderControl,
  }: {
    label: string
    description?: string
    error?: string
    field: string
    renderControl: (props: { id: string; 'data-field': string }) => ReactNode
  }) => (
    <div data-row={field}>
      {label}
      {description}
      {error ? <p role="alert">{error}</p> : null}
      {renderControl({ id: field, 'data-field': field })}
    </div>
  ),
  SettingsList: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  SettingsSection: ({ children, title }: { children?: ReactNode; title: string }) => (
    <section>
      <h2>{title}</h2>
      {children}
    </section>
  ),
  Skeleton: () => <span data-skeleton="" />,
  StatusPanel: ({
    variant,
    headline,
    detail,
    action,
  }: {
    variant?: string
    headline: ReactNode
    detail?: ReactNode
    action?: ReactNode
  }) => (
    <div data-panel={variant}>
      <strong>{headline}</strong>
      <p>{detail}</p>
      {action}
    </div>
  ),
}))

const photo = new File([new Uint8Array(1000)], 'photo.jpg', { type: 'image/jpeg' })
const RESULT: ResizeResult = {
  format: 'webp',
  width: 200,
  height: 150,
  source_width: 1600,
  source_height: 1200,
  strategy: 'scale-to-fit',
}
const NO_OPTIONS: Options = { width: '', height: '', quality: '' }
const chosen: State = {
  ...initialState,
  generation: 1,
  source: { file: photo, preview: 'ok', width: 1600, height: 1200 },
}

function render(overrides: Partial<ImageResizeViewProps> = {}) {
  return renderToStaticMarkup(
    <ImageResizeView
      state={initialState}
      urls={{ source: null, result: null }}
      options={NO_OPTIONS}
      errors={{}}
      dragging={false}
      viewer={null}
      announcement={null}
      handlers={{
        onChoose() {},
        onFile() {},
        onDragging() {},
        onRemove() {},
        onOption() {},
        onSubmit() {},
        onViewer() {},
        onPreviewLoad() {},
        onPreviewError() {},
      }}
      {...overrides}
    />,
  )
}

const resizeButton = (html: string) => html.match(/<button[^>]*type="submit"[^>]*>[^<]*<\/button>/)?.[0] ?? ''

describe('ImageResizeView', () => {
  it('starts empty: one focusable choose button, the empty preview and Resize disabled', () => {
    const html = render()
    expect(html).toContain('Drop a JPEG, PNG or WebP image here')
    expect(html).toMatch(/<button[^>]*data-variant="secondary"[^>]*data-autofocus=""[^>]*>Choose an image<\/button>/)
    expect(html).toMatch(/<button[^>]*data-settings-narrow-action=""[^>]*>Choose an image<\/button>/)
    expect(html.match(/data-variant="secondary"/g)).toHaveLength(1)
    expect(html).not.toContain('data-compact')
    expect(html).toContain('No image yet|Images up to 64 MiB can be resized here and compared with the original.')
    expect(resizeButton(html)).toContain('disabled=""')
    expect(html).toMatch(/<form[^>]*novalidate=""/i)
  })

  it('puts the column in the pane-wide PageMain, so the gutters beside it scroll too', () => {
    expect(render()).toMatch(/<h1>Image resize<\/h1><main class="imgr-main"><div class="imgr">/)
  })

  it('shows the chosen image as a compact bar and as the original figure', () => {
    const html = render({ state: chosen, urls: { source: 'blob:source', result: null } })
    expect(html).toContain('data-compact="true"')
    expect(html).toContain('photo.jpg')
    expect(html).toContain(formatBytes(1000))
    expect(html).toContain('Choose another')
    // A text button, so the shared narrow-pane rule gives it the same touch height as Choose another.
    expect(html).toMatch(/<button[^>]*data-settings-narrow-action=""[^>]*>(?:(?!<\/button>).)*Remove<\/button>/)
    expect(html).toContain('src="blob:source" alt="Original: photo.jpg"')
    expect(html).toContain('1600 × 1200')
    expect(html).toContain('Not resized yet|Set the options and select Resize.')
    // The viewer prints the picture's own size before the description.
    expect(html).toContain(`<figure data-viewer="photo.jpg">${formatBytes(1000)} · image/jpeg</figure>`)
    // Focus lands here when Resize disables or Try again unmounts, so it is named.
    expect(html).toMatch(
      /<div class="imgr-figure" role="group" aria-label="Resized" tabindex="-1"><span>Resized<\/span>/,
    )
    expect(html).toContain('1 to 100, for JPEG and WebP.')
    expect(resizeButton(html)).not.toContain('disabled')
  })

  it('says why an image over 64 MiB is refused', () => {
    const size = MAX_INPUT_BYTES + 1
    const html = render({ state: { ...initialState, notice: { kind: 'too-large', name: 'huge.png', size } } })
    expect(html).toContain('data-panel="warn"')
    expect(html).toContain('huge.png is too large')
    expect(html).toContain(`It is ${formatBytes(size)}. image_resize::resize reads images up to 64 MiB.`)
    expect(resizeButton(html)).toContain('disabled=""')
  })

  it('asks for a file when a drop carries none', () => {
    const html = render({ state: { ...chosen, notice: { kind: 'no-file' } } })
    expect(html).toContain('Drop an image file')
    expect(html).toContain(
      'Links and images dragged from a page are not supported. Save the image, then drop the file.',
    )
  })

  it('holds the result frame while the call runs', () => {
    const html = render({ state: { ...chosen, run: { phase: 'running' } } })
    expect(html).toContain('role="status" aria-label="Resizing"')
    expect(html).toContain('data-skeleton=""')
    expect(resizeButton(html)).toMatch(/disabled=""[^>]*>Resizing…</)
  })

  it('shows the result with its size, the change and a download link', () => {
    const blob = new Blob([new Uint8Array(180)], { type: 'image/webp' })
    const state: State = {
      ...chosen,
      source: { file: photo, preview: 'ok' },
      run: { phase: 'done', result: RESULT, blob, preview: 'ok' },
    }
    const html = render({ state, urls: { source: 'blob:source', result: 'blob:result' } })
    expect(html).toContain('src="blob:result" alt="Resized: photo_200x150.webp"')
    expect(html).toContain(`<figure data-viewer="photo_200x150.webp">${formatBytes(180)} · image/webp</figure>`)
    expect(html).toContain('200 × 150')
    expect(html).toContain('1600 × 1200')
    expect(html).toContain('<div data-tone="ok"><dt>Change</dt><dd>-82%</dd></div>')
    expect(html).toContain('WebP')
    expect(html).toContain('Scale to fit')
    expect(html).toMatch(/<a[^>]*href="blob:result"[^>]*download="photo_200x150.webp"[^>]*>.*Download<\/a>/)
  })

  it("shows the worker's message when the resize fails", () => {
    const error = { code: 'INVALID_ARGS', message: 'input is not a recognized image; send jpeg, png or webp' }
    const html = render({ state: { ...chosen, run: { phase: 'failed', error } } })
    expect(html).toContain('data-panel="alert"')
    expect(html).toContain('Could not resize photo.jpg')
    expect(html).toContain('input is not a recognized image; send jpeg, png or webp')
    expect(html).toContain('Try again')
  })

  it('explains a stream that did not open', () => {
    const html = render({ state: { ...chosen, run: { phase: 'failed', error: new StreamUnavailableError() } } })
    expect(html).toContain('Could not resize photo.jpg')
    expect(html).toContain(
      'The image stream did not open or was cut off. If this happens with every image, the ADE serving this page is older than the page and does not relay streams yet: update the ade worker and reload.',
    )
  })

  it('keeps Resize available when the browser cannot preview the file', () => {
    const file = new File([new Uint8Array(10)], 'scan.png', { type: 'image/png' })
    const html = render({
      state: { ...initialState, generation: 1, source: { file, preview: 'failed' } },
      urls: { source: 'blob:source', result: null },
    })
    expect(html).toContain('Preview unavailable')
    expect(html).toContain('The browser could not display this file.')
    expect(html).not.toContain('<img')
    expect(html).not.toContain('Dimensions')
    expect(html).toContain('PNG is lossless; quality does not apply.')
    expect(resizeButton(html)).not.toContain('disabled')
  })

  it('takes the box and quality as text, so input the browser cannot parse as a number reaches the field check', () => {
    const html = render({ state: chosen })
    for (const field of ['width', 'height', 'quality']) {
      const input = html.match(new RegExp(`<input[^>]*id="${field}"[^>]*>`))?.[0] ?? ''
      expect(input, field).toContain('type="text"')
      expect(input, field).toMatch(/inputmode="numeric"/i)
    }
  })

  it('shows each invalid option next to its field', () => {
    const errors: FieldErrors = {
      width: 'Enter a whole number of pixels, 1 or more.',
      quality: 'Enter a quality from 1 to 100.',
    }
    const html = render({ state: chosen, options: { ...NO_OPTIONS, width: '0', quality: '101' }, errors })
    expect(html).toMatch(/data-row="width">Width<p role="alert">Enter a whole number of pixels, 1 or more.<\/p>/)
    expect(html).toMatch(/data-row="quality">Quality.*<p role="alert">Enter a quality from 1 to 100.<\/p>/)
    expect(html).not.toMatch(/data-row="height">Height<p role="alert">/)
  })
})

describe('focusFallsWithCall', () => {
  it('catches Resize and every control in the Resized figure, the Download link included', () => {
    // A stand-in for the button class the check relies on.
    class Button {
      constructor(readonly type: string) {}
    }
    vi.stubGlobal('HTMLButtonElement', Button)
    const resize = new Button('submit')
    const tryAgain = new Button('button')
    const download = { tagName: 'A' }
    const option = { tagName: 'INPUT' }
    const figure = { contains: (node: unknown) => node === tryAgain || node === download }
    const falls = (active: object | null) => focusFallsWithCall(active as Element | null, figure as unknown as Element)
    try {
      expect(falls(resize)).toBe(true)
      expect(falls(tryAgain)).toBe(true)
      expect(falls(download)).toBe(true)
      expect(falls(option)).toBe(false)
      expect(falls(null)).toBe(false)
    } finally {
      vi.unstubAllGlobals()
    }
  })
})

describe('ImageResizePage', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    // jsdom has neither object URLs nor scrolling.
    URL.createObjectURL = vi.fn(() => 'blob:preview')
    URL.revokeObjectURL = vi.fn()
    Element.prototype.scrollIntoView = vi.fn()
    container = document.createElement('div')
    document.body.append(container)
    root = createRoot(container)
  })

  afterEach(() => {
    act(() => root.unmount())
    container.remove()
  })

  type Call = (id: string, payload: { output_channel: WritableStream }) => Promise<unknown>
  const mount = (call: Call) =>
    act(async () => root.render(<ImageResizePage host={{ iii: { call } } as unknown as Host} />))

  const pick = async (file: File) => {
    const input = container.querySelector<HTMLInputElement>('input[type="file"]') as HTMLInputElement
    Object.defineProperty(input, 'files', { configurable: true, value: [file] })
    await act(async () => input.dispatchEvent(new Event('change', { bubbles: true })))
  }

  const type = async (field: string, text: string) => {
    const input = container.querySelector<HTMLInputElement>(`#${field}`) as HTMLInputElement
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set
    await act(async () => {
      setValue?.call(input, text)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }

  const button = (label: string) =>
    [...container.querySelectorAll('button')].find((b) => b.textContent === label) as HTMLButtonElement
  const submit = () => act(async () => button('Resize').click())

  it('restores options, previews, download and one command registration after hiding', async () => {
    let n = 0
    URL.createObjectURL = vi.fn(() => `blob:${++n}`)
    let finish!: (result: ResizeResult) => void
    const call = vi.fn(
      () =>
        new Promise<ResizeResult>((resolve) => {
          finish = resolve
        }),
    )
    const host = { iii: { call } } as unknown as Host
    let active = 0
    const commands = {
      register: () => {
        active++
        return () => {
          active--
        }
      },
    }
    const show = (mode: 'hidden' | 'visible') =>
      act(async () => {
        root.render(
          <Activity mode={mode}>
            <ImageResizePage host={host} commands={commands} />
          </Activity>,
        )
      })
    await show('visible')
    await pick(photo)
    await type('width', '200')
    await submit()
    expect(container.querySelector('[data-unmount-when-left]')).not.toBeNull()
    await act(async () => finish(RESULT))
    expect(container.querySelector('[data-unmount-when-left]')).toBeNull()
    // jsdom caches the first blob URL read through the anchor's href property.
    const download = () => container.querySelector<HTMLAnchorElement>('a[download]')!
    const original = download().getAttribute('href')
    expect(original).toBe('blob:2')
    await show('hidden')
    expect(active).toBe(0)
    expect(URL.revokeObjectURL).toHaveBeenCalledTimes(2)
    expect(URL.revokeObjectURL).toHaveBeenCalledWith(original)
    await show('visible')
    expect(active).toBe(1)
    expect(container.querySelector<HTMLInputElement>('#width')?.value).toBe('200')
    expect(container.querySelector('img')?.src).toBe('blob:3')
    const restored = download().getAttribute('href')
    expect(restored).toBe('blob:4')
    expect(download().href).toBe(restored)
    expect(container.querySelector<HTMLImageElement>('img[alt^="Resized:"]')?.src).toBe(restored)
    expect(URL.revokeObjectURL).not.toHaveBeenCalledWith(restored)
    expect(call).toHaveBeenCalledTimes(1)
  })

  it("leaves an invalid option to its field's own alert and moves focus there", async () => {
    await mount(vi.fn())
    await pick(photo)
    await type('width', '12px')
    await submit()

    expect(container.querySelector('[data-row="width"] [role="alert"]')?.textContent).toBe(
      'Enter a whole number of pixels, 1 or more.',
    )
    expect(document.activeElement?.id).toBe('width')
    // A summary in the live region would cut off the field's alert, or the alert the summary.
    expect(container.querySelector('output')).toBeNull()
  })

  it('moves focus to Choose when a pick replaces the control that held it', async () => {
    await mount(async (_id, payload) => {
      payload.output_channel.getWriter()
      throw new Error('boom')
    })
    await pick(photo)
    await submit()
    act(() => button('Try again').focus())

    await pick(new File([new Uint8Array(10)], 'other.png', { type: 'image/png' }))
    expect(document.activeElement).toBe(button('Choose another'))

    // A refused pick drops the figures and Remove.
    act(() => button('Remove').focus())
    const huge = new File([new Uint8Array(1)], 'huge.png', { type: 'image/png' })
    Object.defineProperty(huge, 'size', { value: MAX_INPUT_BYTES + 1 })
    await pick(huge)
    expect(document.activeElement).toBe(button('Choose an image'))
  })
})

describe('useObjectUrl', () => {
  it('lets go of a blob once it is gone, so the blob coming back never gets its revoked URL', async () => {
    let next = 0
    const revoked = new Set<string>()
    URL.createObjectURL = vi.fn(() => `blob:${++next}`)
    URL.revokeObjectURL = vi.fn((url: string) => void revoked.add(url))
    const seen: (string | null)[] = []
    function Probe({ blob }: { blob: Blob | null }) {
      seen.push(useObjectUrl(blob))
      return null
    }
    const root = createRoot(document.createElement('div'))
    const blob = new Blob([new Uint8Array([1])])

    for (const shown of [blob, null, blob]) await act(async () => root.render(<Probe blob={shown} />))
    act(() => root.unmount())

    expect(seen.filter(Boolean)).toEqual(['blob:1', 'blob:2'])
    expect(revoked).toEqual(new Set(['blob:1', 'blob:2']))
  })
})
