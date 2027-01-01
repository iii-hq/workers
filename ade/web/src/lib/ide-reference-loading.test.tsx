// @vitest-environment jsdom

import { act, useCallback, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const reveals = vi.hoisted(() => ({ line: vi.fn(), range: vi.fn() }))

// Only mock host-provided visual primitives, not file loading or its cache.
vi.mock('@iii-dev/console-ui', async () => {
  const React = await import('react')
  return {
    Button: ({
      children,
      variant: _variant,
      size: _size,
      ...props
    }: Record<string, unknown>) =>
      React.createElement('button', props, children as React.ReactNode),
    useConfirm: () => ({ confirm: async () => true, dialog: null }),
    IconButton: ({ children, label, ...props }: Record<string, unknown>) =>
      React.createElement(
        'button',
        { ...props, 'aria-label': label },
        children as React.ReactNode,
      ),
    CodeEditor: React.forwardRef(
      (
        {
          value,
          onChange,
        }: { value: string; onChange: (value: string) => void },
        ref,
      ) => {
        React.useImperativeHandle(ref, () => ({
          revealLine: reveals.line,
          revealLines: reveals.range,
        }))
        return React.createElement('textarea', {
          'aria-label': 'buffer',
          value,
          onChange: (e: React.ChangeEvent<HTMLTextAreaElement>) =>
            onChange(e.target.value),
        })
      },
    ),
    ErrorBoundary: ({ children }: { children: React.ReactNode }) => children,
    Markdown: () => null,
    CodeBlock: () => null,
    ImageViewer: () => null,
    Tooltip: ({ children }: { children: React.ReactNode }) => children,
    TooltipTrigger: ({ render }: { render: React.ReactElement }) => render,
    TooltipContent: () => null,
  }
})

import {
  type EditorCache,
  EditorPane,
} from '../../../../ide/ui/src/page/EditorPane'
import {
  htmlPreviewLimits,
  quietPage,
} from '../../../../ide/ui/src/page/rich-preview'

let container: HTMLDivElement
let root: Root
const cache: EditorCache = new Map()
const call = vi.fn()
const noop = () => {}
const host = { iii: { call } } as unknown as React.ComponentProps<
  typeof EditorPane
>['host']

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  cache.clear()
  call.mockReset()
  reveals.line.mockClear()
  reveals.range.mockClear()
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

/** Mount the real pane with an isolated host transport and page-owned cache. */
async function show(path: string, reveal?: { line: number; seq: number }) {
  await act(async () => {
    root.render(
      <EditorPane
        key={path}
        host={host}
        root="/repo"
        rootLabel="repo"
        relPath={path}
        cache={cache}
        createObjectUrl={() => ''}
        releaseUrl={() => {}}
        onDirtyChange={noop}
        onRevealDir={noop}
        onCompare={noop}
        reveal={reveal}
      />,
    )
  })
}

type RevealRequest = {
  path: string
  line: number
  seq: number
  endLine?: number
}

/** Model the page's request acknowledgement across file and refresh remounts. */
function RevealPage({
  path,
  request,
  bump = 0,
}: {
  path: string
  request: RevealRequest
  bump?: number
}) {
  const [pending, setPending] = useState<RevealRequest | null>(request)
  useEffect(() => setPending(request), [request])
  const handled = useCallback((path: string, seq: number) => {
    setPending((current) =>
      current?.path === path && current.seq === seq ? null : current,
    )
  }, [])
  return (
    <EditorPane
      key={`${path}:${bump}`}
      host={host}
      root="/repo"
      rootLabel="repo"
      relPath={path}
      cache={cache}
      createObjectUrl={noImage}
      releaseUrl={() => {}}
      onDirtyChange={noop}
      onRevealDir={noop}
      onCompare={noop}
      richPreview
      reveal={pending?.path === path ? pending : null}
      onRevealHandled={handled}
    />
  )
}

/** No object URLs are needed by these text-file fixtures. */
const noImage = () => ''

/** Exercise textarea edits through React's real change-event delegation. */
async function editBuffer(value: string) {
  const input = container.querySelector('textarea')
  const setValue = Object.getOwnPropertyDescriptor(
    HTMLTextAreaElement.prototype,
    'value',
  )?.set
  if (!input || !setValue) throw new Error('Expected an editable buffer')
  await act(async () => {
    setValue.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('one-shot reference reveals', () => {
  it('preserves preview and does not replay a citation after tab or refresh remounts', async () => {
    call.mockResolvedValue({ content: 'one\ntwo', is_utf8: true })
    const request = { path: 'note.md', line: 2, seq: 1 }
    await act(async () =>
      root.render(<RevealPage path="note.md" request={request} />),
    )
    expect(reveals.line).toHaveBeenCalledExactlyOnceWith(2, undefined)
    await act(async () =>
      container
        .querySelector<HTMLButtonElement>('[aria-label="Show preview"]')
        ?.click(),
    )
    await act(async () =>
      root.render(<RevealPage path="other.ts" request={request} />),
    )
    await act(async () =>
      root.render(<RevealPage path="note.md" request={request} />),
    )
    expect(container.querySelector('[aria-label="Show source"]')).not.toBeNull()
    await act(async () =>
      root.render(<RevealPage path="note.md" request={request} bump={1} />),
    )
    expect(container.querySelector('[aria-label="Show source"]')).not.toBeNull()
    expect(reveals.line).toHaveBeenCalledTimes(1)
    await act(async () =>
      root.render(
        <RevealPage path="note.md" request={{ ...request, seq: 2 }} bump={1} />,
      ),
    )
    expect(reveals.line).toHaveBeenCalledTimes(2)
    expect(
      container.querySelector('[aria-label="Show preview"]'),
    ).not.toBeNull()
  })

  it('snapshots warnings at reveal time and clears them on edit or remount', async () => {
    call.mockResolvedValue({ content: 'one\ntwo', is_utf8: true })
    const request = { path: 'note.ts', line: 2, seq: 1 }
    await act(async () =>
      root.render(<RevealPage path="note.ts" request={request} />),
    )
    await editBuffer('short')
    expect(cache.get('note.ts')?.draft).toBe('short')
    expect(container.querySelector('[role="status"]')).toBeNull()
    const next = { ...request, seq: 2 }
    await act(async () =>
      root.render(<RevealPage path="note.ts" request={next} />),
    )
    expect(container.querySelector('[role="status"]')?.textContent).toContain(
      'exceeds',
    )
    await editBuffer('shorter')
    expect(container.querySelector('[role="status"]')).toBeNull()
    const third = { ...request, seq: 3 }
    await act(async () =>
      root.render(<RevealPage path="note.ts" request={third} />),
    )
    expect(container.querySelector('[role="status"]')).not.toBeNull()
    await act(async () =>
      root.render(<RevealPage path="other.ts" request={third} />),
    )
    await act(async () =>
      root.render(<RevealPage path="note.ts" request={third} />),
    )
    expect(container.querySelector('[role="status"]')).toBeNull()
    expect(reveals.line).toHaveBeenCalledTimes(3)
  })

  it('keeps a pending reveal after a failed read until retry succeeds', async () => {
    call.mockRejectedValueOnce(new Error('permission denied'))
    call.mockResolvedValueOnce({ content: 'one', is_utf8: true })
    const request = { path: 'retry.ts', line: 1, seq: 1 }
    await act(async () =>
      root.render(<RevealPage path="retry.ts" request={request} />),
    )
    expect(reveals.line).not.toHaveBeenCalled()
    const retry = Array.from(container.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('Try again'),
    )
    await act(async () => retry?.click())
    expect(reveals.line).toHaveBeenCalledExactlyOnceWith(1, undefined)
  })
})

describe('IDE reference loading', () => {
  it('does not resurrect a closed tab cache after its read resolves', async () => {
    let finish: (value: unknown) => void = noop
    call.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve
        }),
    )
    call.mockResolvedValueOnce({
      content: 'second',
      is_utf8: true,
      revision: 'v2',
    })
    await show('first.ts')
    await show('second.ts')
    await act(async () => {
      finish({ content: 'stale first', is_utf8: true })
    })
    expect(cache.has('first.ts')).toBe(false)
    expect(cache.get('second.ts')?.draft).toBe('second')
  })

  it('keeps unsaved edits when navigating away and back', async () => {
    cache.set('dirty.ts', {
      draft: 'unsaved edits',
      savedContent: 'original',
      revision: 'v1',
      readOnly: null,
      size: 8,
      mode: 0o644,
    })
    call.mockResolvedValue({ content: 'other', is_utf8: true })
    await show('dirty.ts')
    await show('other.ts')
    await show('dirty.ts', { line: 1, seq: 1 })
    expect(cache.get('dirty.ts')).toMatchObject({
      draft: 'unsaved edits',
      savedContent: 'original',
      revision: 'v1',
    })
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('surfaces worker read failures and allows retrying', async () => {
    call.mockRejectedValueOnce(new Error('permission denied'))
    call.mockResolvedValueOnce({ content: 'readable', is_utf8: true })
    await show('protected.ts')
    expect(container.textContent).toContain('This file could not be opened')
    expect(container.textContent).toContain('permission denied')
    const retry = Array.from(container.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('Try again'),
    )
    await act(async () => {
      retry?.click()
    })
    expect(cache.get('protected.ts')?.draft).toBe('readable')
  })

  it('warns when a citation is beyond the loaded text', async () => {
    call.mockResolvedValue({ content: 'one line', is_utf8: true })
    await show('short.ts', { line: 999, seq: 1 })
    expect(container.querySelector('[role="status"]')?.textContent).toContain(
      'exceeds the current file',
    )
  })
})

/** Model the page's Open preview request, acknowledged like a reveal, with
    the IDE's default of opening files as source. */
function PreviewPage({
  path,
  request,
  bump = 0,
}: {
  path: string
  request: { path: string; seq: number }
  bump?: number
}) {
  const [pending, setPending] = useState<{ path: string; seq: number } | null>(
    request,
  )
  useEffect(() => setPending(request), [request])
  const handled = useCallback((path: string, seq: number) => {
    setPending((current) =>
      current?.path === path && current.seq === seq ? null : current,
    )
  }, [])
  return (
    <EditorPane
      key={`${path}:${bump}`}
      host={host}
      root="/repo"
      rootLabel="repo"
      relPath={path}
      cache={cache}
      createObjectUrl={noImage}
      releaseUrl={() => {}}
      onDirtyChange={noop}
      onRevealDir={noop}
      onCompare={noop}
      previewRequest={pending?.path === path ? pending : null}
      onPreviewHandled={handled}
    />
  )
}

/** A preview is drawn in a task of its own, after the note about it. */
const drawn = () => act(() => new Promise<void>((done) => setTimeout(done, 0)))

describe('explorer Open preview', () => {
  it('opens an HTML file rendered, once, and keeps a later Show source', async () => {
    call.mockResolvedValue({
      content: '<h1>Hello</h1>',
      is_utf8: true,
    })
    const request = { path: 'site/index.html', seq: 1 }
    await act(async () =>
      root.render(<PreviewPage path="site/index.html" request={request} />),
    )
    await drawn()
    expect(
      container.querySelector('iframe[title="preview site/index.html"]'),
    ).not.toBeNull()
    // Plain markup renders whole: no note about what is missing.
    expect(container.querySelector('[role="note"]')).toBeNull()
    await act(async () =>
      container
        .querySelector<HTMLButtonElement>('[aria-label="Show source"]')
        ?.click(),
    )
    expect(container.querySelector('iframe')).toBeNull()
    // A remount (tab switch or refresh) does not replay the request.
    await act(async () =>
      root.render(
        <PreviewPage path="site/index.html" request={request} bump={1} />,
      ),
    )
    await drawn()
    expect(container.querySelector('iframe')).toBeNull()
    expect(
      container.querySelector('[aria-label="Show preview"]'),
    ).not.toBeNull()
    // A new request on the same file shows it again.
    await act(async () =>
      root.render(
        <PreviewPage
          path="site/index.html"
          request={{ ...request, seq: 2 }}
          bump={1}
        />,
      ),
    )
    await drawn()
    expect(container.querySelector('iframe')).not.toBeNull()
  })

  it('says what a static preview leaves out of an app shell', async () => {
    call.mockResolvedValue({
      content:
        '<div id="root"></div><script type="module" src="/src/main.tsx"></script>',
      is_utf8: true,
    })
    await act(async () =>
      root.render(
        <PreviewPage
          path="index.html"
          request={{ path: 'index.html', seq: 1 }}
        />,
      ),
    )
    await drawn()
    expect(container.querySelector('[role="note"]')?.textContent).toContain(
      "scripts don't run",
    )
  })

  it('waits for a failed read to succeed before switching', async () => {
    call.mockRejectedValueOnce(new Error('permission denied'))
    call.mockResolvedValueOnce({ content: '<p>ok</p>', is_utf8: true })
    await act(async () =>
      root.render(
        <PreviewPage path="page.htm" request={{ path: 'page.htm', seq: 1 }} />,
      ),
    )
    expect(container.textContent).toContain('This file could not be opened')
    const retry = Array.from(container.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('Try again'),
    )
    await act(async () => retry?.click())
    await drawn()
    expect(
      container.querySelector('iframe[title="preview page.htm"]'),
    ).not.toBeNull()
  })

  it.each(['site/index.html', 'page.htm'])(
    'gives the frame of %s the prepared document, from the menu and the button',
    async (path) => {
      const content = '<link rel="stylesheet" href="style.css"><h1>Hello</h1>'
      call.mockResolvedValue({ content, is_utf8: true })
      const expectPrepared = () => {
        const frame = container.querySelector('iframe')
        expect(frame?.getAttribute('sandbox')).toBe('')
        expect(frame?.getAttribute('srcdoc')).toBe(quietPage(content))
        expect(frame?.getAttribute('srcdoc')).not.toContain('<link')
      }
      await act(async () =>
        root.render(<PreviewPage path={path} request={{ path, seq: 1 }} />),
      )
      await drawn()
      expectPrepared()
      await act(async () =>
        container
          .querySelector<HTMLButtonElement>('[aria-label="Show source"]')
          ?.click(),
      )
      expect(container.querySelector('iframe')).toBeNull()
      await act(async () =>
        container
          .querySelector<HTMLButtonElement>('[aria-label="Show preview"]')
          ?.click(),
      )
      await drawn()
      expectPrepared()
    },
  )

  it('leaves a file with no rendered view as source', async () => {
    call.mockResolvedValue({ content: 'const a = 1', is_utf8: true })
    await act(async () =>
      root.render(
        <PreviewPage path="main.ts" request={{ path: 'main.ts', seq: 1 }} />,
      ),
    )
    expect(container.querySelector('textarea')).not.toBeNull()
    expect(container.querySelector('iframe')).toBeNull()
  })
})

describe('quietPage', () => {
  const parse = (contents: string) =>
    new DOMParser().parseFromString(quietPage(contents), 'text/html')

  /** Every element's name, those inside a template included. */
  const names = (within: ParentNode): string[] =>
    [...within.querySelectorAll('*')].flatMap((el) => [
      el.localName,
      ...(el instanceof HTMLTemplateElement ? names(el.content) : []),
    ])

  it('puts its policy before anything of the file', () => {
    const file =
      '<!DOCTYPE html><html><head><title>Hi</title></head><body>x</body></html>'
    expect(quietPage(file)).toBe(
      `<!doctype html><meta http-equiv="x-dns-prefetch-control" content="off"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:">${file}`,
    )
    const [prefetch, policy] = parse(file).head.children
    expect(prefetch?.getAttribute('http-equiv')).toBe('x-dns-prefetch-control')
    expect(policy?.getAttribute('http-equiv')).toBe('Content-Security-Policy')
  })

  it.each([
    '<link rel="stylesheet" href="a.css">',
    '<LINK REL="stylesheet" HREF="a.css">',
    '<link\trel="stylesheet" href="a.css">',
    '<link\nrel="stylesheet" href="a.css">',
    '<link\r\nrel="stylesheet" href="a.css">',
    '<link\frel="stylesheet" href="a.css">',
    '<link/rel="stylesheet" href="a.css"/>',
    '<link>',
    '<<link rel="stylesheet" href="a.css">',
    '<noscript><link rel="stylesheet" href="a.css"></noscript>',
    '<svg><foreignObject><link rel="stylesheet" href="a.css"></foreignObject></svg>',
    '<div><template shadowrootmode="open"><link rel="stylesheet" href="a.css"></template></div>',
    '<iframe src="a.html"></iframe>',
    '<IFrame/src="a.html"/>',
    '<iframe srcdoc="<link rel=stylesheet href=a.css>"></iframe>',
    '<iframe><link rel="stylesheet" href="a.css"></iframe>',
    '<frameset cols="50%,50%"><frame src="a.html"><FRAME src="b.html"></frameset>',
  ])('leaves no link or frame of %j', (contents) => {
    const left = names(parse(contents))
    expect(left).not.toContain('link')
    expect(left).not.toContain('iframe')
    expect(left).not.toContain('frame')
  })

  it("keeps a file's head when the file starts with a byte order mark", () => {
    const page = parse(
      '\uFEFF<!doctype html><html><head><title>Hi</title><style>h1{margin:0}</style></head><body><h1>Hi</h1></body></html>',
    )
    expect(page.head.querySelector('style')).not.toBeNull()
    expect(page.body.textContent).toBe('Hi')
  })

  it("does not draw what an embedded page's tags hold", () => {
    const page = parse(
      '<h1>Hi</h1><IFrame src="a.html">Loading <b>this</b><style>p{color:red}</style></iframe ><p>After</p>',
    )
    expect(page.querySelector('b, style')).toBeNull()
    expect(page.querySelector('body > p')?.textContent).toBe('After')
  })

  it('leaves names that only start the same', () => {
    const file =
      '<linkage>a</linkage><link-list>b</link-list><framed>c</framed>'
    expect(quietPage(file).endsWith(file)).toBe(true)
  })

  it("keeps the page's own structure", () => {
    const page = parse(
      '<!doctype html><html lang="pt"><head><meta charset="utf-8"><link rel="stylesheet" href="a.css"><meta name="color-scheme" content="dark"><style>main{color:red}</style></head><body class="home"><main>Hi</main></body></html>',
    )
    expect(page.compatMode).toBe('CSS1Compat')
    expect(page.documentElement.lang).toBe('pt')
    expect(page.head.querySelector('style')).not.toBeNull()
    expect(page.head.querySelector('meta[name="color-scheme"]')).not.toBeNull()
    expect(page.body.className).toBe('home')
    expect([...page.body.children].map((el) => el.localName)).toEqual(['main'])
  })
})

describe('htmlPreviewLimits', () => {
  it.each([
    '<h1>Hi</h1><style>h1{color:red}</style>',
    '<p style="color:red">Hi</p>',
    '<img src="data:image/png;base64,AA"><img srcset="data:image/png;base64,AA 2x">',
    '<style>@font-face{font-family:a;src:url("data:font/woff2;base64,AA")} p{background:url(data:image/png;base64,AA)}</style>',
    // Links the page navigates to are not resources it needs.
    '<a href="./about.html">About</a><a href="https://example.com">Site</a>',
    // These draw nothing on the page.
    '<link rel="canonical" href="https://example.com/"><link rel="preconnect" href="https://example.com"><link rel="icon" href="icon.png">',
    '<svg><use href="#shape"/></svg><p style="fill:url(#paint)">Hi</p>',
    '<img src="">',
  ])('is null for markup that renders whole: %s', (contents) => {
    expect(htmlPreviewLimits(contents)).toBeNull()
  })

  it.each([
    '<link rel="stylesheet" href="style.css">',
    '<link href="https://cdn.example/a.css" rel="stylesheet">',
    "<img src='/logo.png'>",
    '<img src="https://example.com/logo.png">',
    '<img srcset="logo.png 1x, logo@2x.png 2x">',
    '<table background=paper.png>',
    '<video src="film.mp4"></video>',
    '<video poster="film.png"></video>',
    '<audio controls><source src="data:audio/mpeg;base64,AA"></audio>',
    '<style>p{background:url(paper.png)}</style>',
    '<p style="background:url(\'//example.com/paper.png\')">Hi</p>',
    '<style>@import "base.css";</style>',
    '<style>@import url(https://cdn.example/base.css);</style>',
    '<svg><image href="photo.png"/></svg>',
    '<svg><use xlink:href="icons.svg#star"/></svg>',
    '<iframe src="https://example.com"></iframe>',
    '<iframe srcdoc="Hi"></iframe>',
    '<object data="film.swf"></object>',
  ])('says that what %s links to is not shown', (contents) => {
    expect(htmlPreviewLimits(contents)).toBe(
      "Static preview: linked files, like stylesheets and images, don't load, nor do video, audio or embedded pages.",
    )
  })

  it('names scripts, alone or with linked files', () => {
    expect(
      htmlPreviewLimits('<script>new URL("a", document.baseURI)</script>'),
    ).toBe(
      "Static preview: scripts don't run, so anything they draw is missing.",
    )
    expect(htmlPreviewLimits('<script src="./app.js"></script>')).toBe(
      "Static preview: scripts don't run and linked files don't load, so parts of the page may be missing.",
    )
  })
})
