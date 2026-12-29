import { cloneElement, isValidElement, type ReactNode, useMemo } from 'react'
import { drawTree, markdownTree, OpensItems } from '@/lib/markdown'
import { cn } from '@/lib/utils'
import type { ItemText } from '../types'
import { adfTree } from './adf'
import { useItemActions } from './item-actions'
import { adfText, readableMarkdown } from './readable-markdown'
import { referencesIn } from './references/references'
import { ServiceLink } from './ServiceLink'

interface Linked {
  href?: unknown
  src?: unknown
  children?: ReactNode
}

interface From {
  base: string
  /** Where `/uploads/…` is; without it `/` is the host. */
  uploads?: string | null
}

function absolute(address: unknown, { base, uploads }: From): string | null {
  if (typeof address !== 'string' || !address) return null
  if (/^[a-z][a-z\d+.-]*:/i.test(address)) return null
  try {
    if (!uploads || !/^\/(?!\/)/.test(address))
      return new URL(address, base).href
    return address.startsWith('/uploads/')
      ? new URL(uploads.replace(/\/$/, '') + address).href
      : new URL(address.replace(/^\/+/, './'), base).href
  } catch {
    return null
  }
}

/**
 * Leads relative links and pictures to the service. Without that they would
 * start from the console's own address.
 */
export function onBase(node: ReactNode, from: From): ReactNode {
  if (Array.isArray(node)) return node.map((child) => onBase(child, from))
  if (!isValidElement<Linked>(node)) return node
  const { href, src, children } = node.props
  const link = absolute(href, from)
  const picture = absolute(src, from)
  return cloneElement(
    node,
    {
      ...(link ? { href: link } : {}),
      ...(picture ? { src: picture } : {}),
    },
    ...(children === undefined ? [] : [onBase(children, from)]),
  )
}

/** Atlassian's text; `null` when it can't be drawn, then its words are left. */
function drawnAdf(value: string): ReactNode {
  const tree = adfTree(value)
  try {
    return tree && drawTree(tree)
  } catch {
    return null
  }
}

/** Also a document with nothing in it. */
export const isBlank = ({ markup, value }: ItemText): boolean =>
  !value.trim() || (markup === 'adf' && adfTree(value)?.children?.length === 0)

/**
 * What somebody wrote, drawn by the chat's Markdown: a picture from another
 * host waits for a click, HTML is never drawn.
 */
export function SaidText({
  text,
  url,
  className,
}: {
  text: ItemText
  /** Where all of it stands, if not on the item's own page. */
  url?: string
  className?: string
}) {
  const { answer } = useItemActions()
  const { markup, value, base_url, uploads_url, cut } = text
  const { provider, scope, url: itemUrl } = answer.item
  const drawn = useMemo(() => {
    if (markup === 'markdown')
      return markdownTree(
        readableMarkdown(value),
        true,
        referencesIn({ provider, scope, url: itemUrl }),
      )
    return markup === 'adf' ? drawnAdf(value) : null
  }, [markup, value, provider, scope, itemUrl])
  return (
    <div
      dir="auto"
      className={cn(
        'chat-prose [&_p:first-child]:mt-0! [&_p:last-child]:mb-0! min-w-0 text-ink wrap-anywhere',
        className,
      )}
    >
      {drawn ? (
        <OpensItems value={false}>
          {onBase(drawn, {
            base: base_url || answer.item.url,
            uploads: uploads_url,
          })}
        </OpensItems>
      ) : (
        <p className="text-sm whitespace-pre-wrap">
          {markup === 'adf' ? adfText(value) : value}
        </p>
      )}
      {cut ? (
        <p className="mt-2 flex flex-wrap items-center gap-x-2 text-xs text-ink-faint">
          This is only the start of a long text.
          <ServiceLink url={url} variant="link" size="xs">
            Read all of it
          </ServiceLink>
        </p>
      ) : null}
    </div>
  )
}
