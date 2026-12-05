import { type Block, type Inline, parseMarkdown } from '@iii-dev/native-ui-web/markdown'
import Link from 'next/link'
import type { ReactNode } from 'react'
import { anchorOf } from '@/lib/anchor'
import { BASE_PATH } from '@/lib/site'
import { CodeBlock } from './code-block'
import { ExampleBlock } from './example-block'

export { anchorOf }

function plain(inlines: Inline[]): string {
  return inlines
    .map((i) => {
      switch (i.type) {
        case 'text':
        case 'code':
          return i.text
        case 'em':
        case 'strong':
        case 'del':
        case 'link':
          return plain(i.children)
        case 'image':
          return i.alt
        default:
          return ' '
      }
    })
    .join('')
}

function InlineView({ inlines }: { inlines: Inline[] }): ReactNode {
  return inlines.map((i, k) => {
    switch (i.type) {
      case 'text':
        return i.text
      case 'code':
        return <code key={k}>{i.text}</code>
      case 'break':
        return <br key={k} />
      case 'softbreak':
        return ' '
      case 'em':
        return (
          <em key={k}>
            <InlineView inlines={i.children} />
          </em>
        )
      case 'strong':
        return (
          <strong key={k}>
            <InlineView inlines={i.children} />
          </strong>
        )
      case 'del':
        return (
          <del key={k}>
            <InlineView inlines={i.children} />
          </del>
        )
      case 'link':
        if (i.href.startsWith('/') && /\.(md|txt|json)(#|$)/.test(i.href)) {
          // A file the site serves (a page's Markdown, llms.txt, catalog.json): a plain link, not a page.
          return (
            <a key={k} href={`${BASE_PATH}${i.href}`}>
              <InlineView inlines={i.children} />
            </a>
          )
        }
        return i.href.startsWith('/') ? (
          // Site links resolve under the base path.
          <Link key={k} href={i.href} prefetch={false}>
            <InlineView inlines={i.children} />
          </Link>
        ) : (
          <a key={k} href={i.href} target="_blank" rel="noopener noreferrer">
            <InlineView inlines={i.children} />
          </a>
        )
      case 'image':
        return i.alt
      default:
        return null
    }
  })
}

function BlockView({ block }: { block: Block }): ReactNode {
  switch (block.type) {
    case 'heading': {
      const id = anchorOf(plain(block.children))
      const content = (
        <>
          <InlineView inlines={block.children} />
          <a className="anchor" href={`#${id}`} aria-label="Link to this section" tabIndex={-1}>
            #
          </a>
        </>
      )
      if (block.level === 1) return <h1 id={id}>{content}</h1>
      if (block.level === 2) return <h2 id={id}>{content}</h2>
      if (block.level === 3) return <h3 id={id}>{content}</h3>
      return <h4 id={id}>{content}</h4>
    }
    case 'paragraph':
      return (
        <p>
          <InlineView inlines={block.children} />
        </p>
      )
    case 'code':
      if (block.lang === 'example') return <ExampleBlock id={block.text.trim()} />
      return <CodeBlock code={block.text} language={block.lang === 'text' ? null : block.lang} />
    case 'quote':
      return (
        <blockquote>
          <Blocks blocks={block.children} />
        </blockquote>
      )
    case 'list': {
      const items = block.items.map((item, k) => (
        <li key={k}>
          {block.tight && item.children.length === 1 && item.children[0].type === 'paragraph' ? (
            <InlineView inlines={item.children[0].children} />
          ) : (
            <Blocks blocks={item.children} />
          )}
        </li>
      ))
      return block.ordered ? <ol start={block.start}>{items}</ol> : <ul>{items}</ul>
    }
    case 'table':
      return (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                {block.head.map((c, k) => (
                  <th key={k} style={{ textAlign: block.align[k] ?? undefined }}>
                    <InlineView inlines={c} />
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, r) => (
                <tr key={r}>
                  {row.map((c, k) => (
                    <td key={k} style={{ textAlign: block.align[k] ?? undefined }}>
                      <InlineView inlines={c} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )
    case 'rule':
      return <hr />
  }
}

function Blocks({ blocks }: { blocks: Block[] }): ReactNode {
  return blocks.map((b, k) => <BlockView key={k} block={b} />)
}

/** A page's Markdown as semantic HTML, drawn on the server; ```example blocks become live previews. */
export function Prose({ markdown }: { markdown: string }) {
  return (
    <div className="prose">
      <Blocks blocks={parseMarkdown(markdown)} />
    </div>
  )
}
