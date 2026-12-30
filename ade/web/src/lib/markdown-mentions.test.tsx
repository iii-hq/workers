import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { FileNavigationContext } from './file-navigation'
import { Markdown } from './markdown'

describe('Markdown mention pills', () => {
  it('renders /skill:<id> as a command pill that hides the namespace', () => {
    const html = renderToStaticMarkup(
      <Markdown>{'run /skill:coder/index now.'}</Markdown>,
    )
    expect(html).toContain('data-slash-command="/skill:coder/index"')
    expect(html).toContain('>coder/index</span>')
    expect(html).not.toContain('skill:coder/index</span>')
    expect(html).toContain(' now.')
  })

  it('keeps a trailing period out of the id', () => {
    const html = renderToStaticMarkup(
      <Markdown>{'use /skill:review-pr.'}</Markdown>,
    )
    expect(html).toContain('data-slash-command="/skill:review-pr"')
    expect(html).toContain('</span>.')
  })

  it('leaves a literal inside code and a slash inside a word alone', () => {
    const html = renderToStaticMarkup(
      <Markdown>{'`/skill:x` and either/skill:y'}</Markdown>,
    )
    expect(html).not.toContain('data-slash-command')
  })

  it('still renders function and file mentions', () => {
    const html = renderToStaticMarkup(
      <Markdown>{'call @fn(engine::echo) in #file(src/a.ts)'}</Markdown>,
    )
    expect(html).toContain('data-function-id="engine::echo"')
    expect(html).toContain('data-file-path="src/a.ts"')
  })
})

describe('Things a message names', () => {
  const inChat = (text: string) =>
    renderToStaticMarkup(
      <FileNavigationContext value={async () => {}}>
        <Markdown>{text}</Markdown>
      </FileNavigationContext>,
    )

  it('calls a file by its short name, and still has its whole path', () => {
    const html = inChat('see `src/chat/timeline.ts` and `src/chat/index.ts`')
    expect(html).toContain('</span>timeline.ts</span>')
    expect(html).toContain('</span>chat/index.ts</span>')
    expect(html.replace(/<[^>]+>/g, '')).toContain(
      'see src/chat/timeline.ts and src/chat/index.ts',
    )
  })

  it('tells two files of one name apart', () => {
    const html = inChat('`old/foo.ts` is `new/foo.ts` now')
    expect(html).toContain('>old/foo.ts</span>')
    expect(html).toContain('>new/foo.ts</span>')
  })

  it('leaves code that only looks like a file as code', () => {
    const html = inChat('`constructor`, `this.props` and `app.config`')
    expect(html).not.toContain('data-kind="file"')
  })

  it('draws a link as its file only when its words are the file', () => {
    expect(inChat('[a.ts](src/a.ts)')).toContain('data-kind="file"')
    expect(inChat('[src/a.ts](src/a.ts)')).toContain('data-kind="file"')
    expect(inChat('[the parser](src/a.ts)')).not.toContain('data-kind="file"')
    expect(inChat('[b.ts](src/a.ts)')).not.toContain('data-kind="file"')
  })

  it('keeps an empty line in code', () => {
    const html = inChat('```ts\na()\n\nb()\n```')
    expect(html).not.toMatch(/style="display:inline-block"/)
    expect(html.replace(/<[^>]+>/g, '')).toContain('a()\n\nb()')
  })
})
