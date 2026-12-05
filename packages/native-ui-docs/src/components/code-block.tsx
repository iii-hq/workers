import { highlightLines } from '@iii-dev/native-ui-web/highlight'
import { Fragment } from 'react'
import { CopyButton } from './copy-button'

const DIFF_CLASS: Record<string, string> = {
  add: 'nui-c-addition',
  del: 'nui-c-deletion',
  hunk: 'nui-c-comment',
  head: 'nui-c-comment',
}

/**
 * Code coloured on the server with the web host's highlighter: the iii app's editor colours (the CodeView's),
 * dark or light with the page (a `.nui-root` without a theme of its own follows `<html data-theme>`).
 */
export function CodeBlock({
  code,
  language,
  title,
  className,
}: {
  code: string
  language: string | null
  title?: string
  className?: string
}) {
  const text = code.replace(/\n$/, '')
  const lines = highlightLines(text, language)
  return (
    <figure className={className ? `code-block ${className}` : 'code-block'}>
      {title ? (
        <figcaption className="code-block-title">
          <span>{title}</span>
          <CopyButton text={text} />
        </figcaption>
      ) : (
        <CopyButton text={text} floating />
      )}
      <pre className="nui-root code-block-pre" data-language={language ?? undefined}>
        <code>
          {lines.map((line, i) => (
            <Fragment key={i}>
              {i > 0 ? '\n' : null}
              <span className={line.diff ? `code-line ${DIFF_CLASS[line.diff]}` : 'code-line'}>
                {line.segments.map((s, j) =>
                  s.kind ? (
                    <span key={j} className={`nui-c-${s.kind}`}>
                      {s.text}
                    </span>
                  ) : (
                    s.text
                  ),
                )}
              </span>
            </Fragment>
          ))}
        </code>
      </pre>
    </figure>
  )
}
