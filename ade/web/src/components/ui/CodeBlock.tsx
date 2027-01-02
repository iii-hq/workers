import { Check, Copy, Eye, WrapText } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { InlineFileMark } from '@/components/ui/InlineFileMark'
import { copyTextToClipboard } from '@/lib/clipboard'
import { languageIcon } from '@/lib/inline-code-kind'
import { CodeHighlight } from '@/lib/syntax'
import { cn } from '@/lib/utils'
import { IconButton } from './IconButton'
import './code-block.css'

/** Fences whose lines are commands a reader will paste into a terminal. */
const SHELL_LANGUAGES = new Set([
  'bash',
  'sh',
  'shell',
  'zsh',
  'console',
  'terminal',
])

/** Prism ids for the aliases people actually type after a fence. */
const LANGUAGE_ALIASES: Record<string, string> = {
  console: 'bash',
  terminal: 'bash',
  js: 'javascript',
  jsx: 'jsx',
  ts: 'typescript',
  tsx: 'tsx',
  py: 'python',
  rs: 'rust',
  yml: 'yaml',
  md: 'markdown',
}

export function isShellLanguage(language: string | undefined): boolean {
  return language !== undefined && SHELL_LANGUAGES.has(language)
}

/**
 * Which shell lines read as commands: anything that is not blank, not a
 * comment, not an indented continuation, and not the tail of a `\`
 * line-continuation. Those get the `$` prompt; the rest stay bare.
 */
export function shellPromptLines(code: string): boolean[] {
  const lines = code.split('\n')
  return lines.map((line, index) => {
    if (line.trim().length === 0) return false
    if (/^\s/.test(line)) return false
    if (line.trimStart().startsWith('#')) return false
    const previous = index > 0 ? lines[index - 1] : ''
    if (/\\\s*$/.test(previous)) return false
    return true
  })
}

interface CodeBlockProps {
  code: string
  /** The fence's language id as written, lower-cased; undefined for a bare fence. */
  language?: string
  /** Which file the code is from, instead of the language's name. */
  file?: ReactNode
  /** What the code looks like when it is done: an eye in the head shows it. */
  result?: ReactNode
  className?: string
}

/** The language's own symbol, as on its files; its name where it has none. */
function Language({ name }: { name: string }) {
  const icon = languageIcon(name)
  if (!icon) return <span>{name}</span>
  return (
    <span title={name}>
      <InlineFileMark icon={icon} />
      <span className="sr-only">{name}</span>
    </span>
  )
}

/**
 * A fenced code block: a header that names the language and stays in view for
 * as long as the code is, with a switch for the line wrap and a copy button,
 * and the highlighted source beneath. Long lines wrap until the reader says
 * otherwise; a wrap is never in what is copied. Shell fences prefix each command line with a
 * `$` prompt drawn as a pseudo-element, so the reader can tell commands
 * from output while selection and the copy button only ever carry the
 * source itself.
 */
export function CodeBlock({
  code,
  language,
  file,
  result,
  className,
}: CodeBlockProps) {
  const shell = isShellLanguage(language)
  const prismLanguage = language
    ? (LANGUAGE_ALIASES[language] ?? language)
    : 'text'
  const prompts = shell ? shellPromptLines(code) : undefined
  const [wrapped, setWrapped] = useState(true)
  const [looking, setLooking] = useState(false)
  const showResult = looking && result !== undefined
  return (
    <div
      className={cn('chat-code-block code-theme-editor', className)}
      data-code-block=""
      data-language={language ?? undefined}
      data-shell={shell || undefined}
      data-wrapped={wrapped || undefined}
    >
      <div className="chat-code-block__head" data-find-skip="">
        <span className="chat-code-block__lang">
          {file ?? (language ? <Language name={language} /> : '')}
        </span>
        {result === undefined ? null : (
          <IconButton
            label="Show as finished text"
            size="xs"
            aria-pressed={showResult}
            onClick={() => setLooking((value) => !value)}
          >
            <Eye className="size-4" />
          </IconButton>
        )}
        {showResult ? null : (
          <IconButton
            label="Wrap lines"
            size="xs"
            aria-pressed={wrapped}
            onClick={() => setWrapped((value) => !value)}
          >
            <WrapText className="size-4" />
          </IconButton>
        )}
        <CodeCopyButton code={code} />
      </div>
      {showResult ? (
        <div className="chat-code-block__result">{result}</div>
      ) : (
        <CodeHighlight
          code={code}
          language={prismLanguage}
          className="chat-code-block__pre"
          wrap={wrapped}
          linePrompt={prompts ? (_line, index) => prompts[index] : undefined}
        />
      )}
    </div>
  )
}

/**
 * Copy → copied is a crossfade of two icons in one cell (scale, blur and
 * opacity, 200ms on the standard curve), with a scale-down on press so the
 * button acknowledges the click before the clipboard does.
 */
function CodeCopyButton({ code }: { code: string }) {
  const [copied, setCopied] = useState(false)
  const copy = () => {
    void copyTextToClipboard(code).then((ok) => {
      if (!ok) return
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1400)
    })
  }
  return (
    <IconButton
      label={copied ? 'Copied' : 'Copy code'}
      size="xs"
      onClick={copy}
    >
      <span
        className="chat-code-block__copy-icons"
        data-copied={copied || undefined}
        aria-hidden="true"
      >
        <Copy className="size-4" data-icon="copy" />
        <Check className="size-4 text-ok" data-icon="check" />
      </span>
    </IconButton>
  )
}
