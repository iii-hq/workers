/** The buttons that put marks around what is written. Whether they show stays with this browser. */

import { Code, Link, List, ListOrdered, MessageSquareQuote, SquareCode } from '@iii-workers/icons'
import { type CSSProperties, Fragment, type ReactNode, useSyncExternalStore } from 'react'
import type { Mark } from './format'

const KEY = 'chat-client:formatting'
const listeners = new Set<() => void>()
let shown: boolean | null = null

function read(): boolean {
  if (shown === null) {
    try {
      shown = localStorage.getItem(KEY) === 'on'
    } catch {
      shown = false
    }
  }
  return shown
}

/** The same in every field of the page. */
export function useFormatting(): [boolean, () => void] {
  const on = useSyncExternalStore((listener) => {
    listeners.add(listener)
    return () => listeners.delete(listener)
  }, read)
  return [
    on,
    () => {
      shown = !on
      try {
        localStorage.setItem(KEY, shown ? 'on' : 'off')
      } catch {
        // It holds until the page is closed.
      }
      for (const listener of listeners) listener()
    },
  ]
}

const mac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)
const keys = (key: string, shift = false) =>
  mac ? `${shift ? '⇧' : ''}⌘${key}` : `Ctrl+${shift ? 'Shift+' : ''}${key}`

const letter = (text: string, style: CSSProperties) => (
  <span className="tc-format__letter" style={style}>
    {text}
  </span>
)

const GROUPS: { mark: Mark; label: string; keys?: string; icon: ReactNode }[][] = [
  [
    { mark: 'bold', label: 'Bold', keys: keys('B'), icon: letter('B', { fontWeight: 700 }) },
    {
      mark: 'italic',
      label: 'Italic',
      keys: keys('I'),
      icon: letter('I', { fontFamily: 'Georgia, serif', fontSize: 17, fontStyle: 'italic' }),
    },
    {
      mark: 'strike',
      label: 'Strike',
      keys: keys('X', true),
      icon: letter('S', { textDecorationLine: 'line-through' }),
    },
    { mark: 'code', label: 'Code', keys: keys('C', true), icon: <Code size={17} /> },
  ],
  [
    { mark: 'list', label: 'List', keys: keys('8', true), icon: <List size={17} /> },
    { mark: 'quote', label: 'Quote', keys: keys('9', true), icon: <MessageSquareQuote size={17} /> },
  ],
  [
    { mark: 'numbers', label: 'Numbered list', keys: keys('7', true), icon: <ListOrdered size={17} /> },
    { mark: 'block', label: 'Code block', icon: <SquareCode size={17} /> },
    { mark: 'link', label: 'Link', icon: <Link size={17} /> },
  ],
]

export function FormatRow({ on, onPress }: { on: ReadonlySet<Mark>; onPress: (mark: Mark) => void }) {
  return (
    <div aria-label="Formatting" className="tc-format" role="toolbar">
      {GROUPS.map((group, i) => (
        <Fragment key={group[0].mark}>
          {i > 0 ? <i /> : null}
          {group.map(({ mark, label, keys, icon }) => (
            <button
              aria-label={label}
              aria-pressed={on.has(mark)}
              className="tc-tool"
              key={mark}
              onClick={() => onPress(mark)}
              // The field keeps the caret and what is selected.
              onMouseDown={(e) => e.preventDefault()}
              title={keys ? `${label} ${keys}` : label}
              type="button"
            >
              {icon}
            </button>
          ))}
        </Fragment>
      ))}
    </div>
  )
}
