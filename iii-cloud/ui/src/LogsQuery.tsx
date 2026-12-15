// The Logs query bar: one field whose filters are tokens at its start (`source worker ×`), free text after them.
// Typing `worker:api` and a space makes a token; Enter or leaving the field says the text; `/` focuses it.
import { Kbd } from '@iii-dev/console-ui'
import { Search, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { parseToken } from './loglines'
import type { LogsFilter } from './route'

export type Token = { key: string; name: string; value: string; remove: string; onRemove: () => void }

export function QueryBar({
  tokens,
  text,
  placeholder,
  deployId,
  onText,
  onToken,
}: {
  tokens: Token[]
  text: string
  placeholder: string
  deployId: (v: string) => string | undefined
  onText: (text: string) => void
  onToken: (patch: Partial<LogsFilter>) => void
}) {
  const [draft, setDraft] = useState(text)
  useEffect(() => setDraft(text), [text])
  const input = useRef<HTMLInputElement>(null)
  // `/` is the page's own search here: it goes before the header's Find, which takes it everywhere else.
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null
      if (e.key !== '/' || e.metaKey || e.ctrlKey || e.altKey) return
      if (t && (/^(input|textarea|select)$/i.test(t.tagName) || t.isContentEditable)) return
      e.preventDefault()
      e.stopImmediatePropagation()
      input.current?.focus()
    }
    window.addEventListener('keydown', key, true)
    return () => window.removeEventListener('keydown', key, true)
  }, [])
  const say = (t: string) => t.trim() !== text && onText(t.trim())
  const change = (v: string) => {
    if (/\s$/.test(v)) {
      const words = v.trimEnd().split(/\s+/)
      const patch = parseToken(words.at(-1) ?? '', deployId)
      if (patch) {
        onToken(patch)
        const rest = words.slice(0, -1).join(' ')
        return setDraft(rest ? `${rest} ` : '')
      }
    }
    setDraft(v)
  }
  return (
    <div className="lg-qbar" data-on={tokens.length > 0 || undefined}>
      <Search aria-hidden />
      {tokens.map((t) => (
        <span key={t.key} className="lg-token">
          <span className="lg-token-key">{t.name}</span>
          {t.value}
          <button type="button" aria-label={t.remove} onClick={t.onRemove}>
            <X aria-hidden />
          </button>
        </span>
      ))}
      <input
        ref={input}
        type="text"
        className="lg-qinput"
        aria-label="Search the lines"
        placeholder={tokens.length ? '' : placeholder}
        autoComplete="off"
        spellCheck={false}
        value={draft}
        onChange={(e) => change(e.target.value)}
        onBlur={() => say(draft)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') say(draft)
          // Backspace on an empty field takes the last token off.
          if (e.key === 'Backspace' && !draft) tokens.at(-1)?.onRemove()
        }}
      />
      <Kbd className="lg-qkey">/</Kbd>
    </div>
  )
}
