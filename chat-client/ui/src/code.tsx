/** Code in a message, and the first lines of a file: in colours, to copy, and folded when it is long. */

import { CodeHighlight } from '@iii-dev/console-ui'
import { useMemo, useState } from 'react'
import { CopyButton } from './bits'

/** More lines than this fold, to these. */
const FOLD = 20
const FOLDED = 16

/** What people write after the fence, as the highlighter calls it. */
const CALLED: Record<string, string> = {
  bat: 'batch',
  cs: 'csharp',
  htm: 'markup',
  html: 'markup',
  js: 'javascript',
  kt: 'kotlin',
  md: 'markdown',
  mjs: 'javascript',
  py: 'python',
  rb: 'ruby',
  rs: 'rust',
  sh: 'bash',
  shell: 'bash',
  svg: 'markup',
  ts: 'typescript',
  xml: 'markup',
  yml: 'yaml',
  zsh: 'bash',
}
export const languageOf = (name: string): string => {
  const lower = name.toLowerCase()
  return Object.hasOwn(CALLED, lower) ? CALLED[lower] : lower
}

export function CodeBlock({
  code,
  language,
  fold = FOLD,
  folded = FOLDED,
}: {
  code: string
  language: string
  fold?: number
  folded?: number
}) {
  const [all, setAll] = useState(false)
  const lines = useMemo(() => code.split('\n'), [code])
  const long = lines.length > fold
  return (
    <div className="tc-code-block">
      <CodeHighlight
        code={long && !all ? lines.slice(0, folded).join('\n') : code}
        language={languageOf(language) || 'plain'}
      />
      <span className="tc-code-block__copy">
        <CopyButton label="Copy" size="xs" text={code} />
      </span>
      {long ? (
        <button aria-expanded={all} className="tc-link" onClick={() => setAll(!all)} type="button">
          {all ? 'Show less' : `Show all ${lines.length} lines`}
        </button>
      ) : null}
    </div>
  )
}
