'use client'

import { Check, Copy } from '@iii-workers/icons'
import { useState } from 'react'
import { type Events, track } from '@/lib/analytics'

async function copy(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) return navigator.clipboard.writeText(text)
  // An insecure origin (http on a LAN address): the old way.
  const area = document.createElement('textarea')
  area.value = text
  area.setAttribute('readonly', '')
  area.style.position = 'fixed'
  area.style.opacity = '0'
  document.body.append(area)
  area.select()
  document.execCommand('copy')
  area.remove()
}

/** Copies `text`, or what `fetchText` returns (a page's Markdown), and says so for a moment. */
export function CopyButton({
  text,
  fetchText,
  floating,
  label,
  what = fetchText ? 'page' : 'code',
}: {
  text?: string
  fetchText?: string
  floating?: boolean
  /** Draws a labelled chip (`Copy page`) instead of an icon button. */
  label?: string
  /** What it is, for the analytics. */
  what?: Events['code_copied']['what']
}) {
  const [done, setDone] = useState(false)
  const onClick = async () => {
    try {
      const value = fetchText ? await (await fetch(fetchText)).text() : (text ?? '')
      await copy(value)
      track('code_copied', { what, how: 'copy' })
      setDone(true)
      setTimeout(() => setDone(false), 1500)
    } catch {
      // Nothing to say: the button just doesn't confirm.
    }
  }
  const icon = done ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />
  if (label) {
    return (
      <button type="button" className="chip-link" onClick={onClick} data-copied={done || undefined}>
        {icon}
        {done ? 'Copied' : label}
      </button>
    )
  }
  return (
    <button
      type="button"
      className="copy-button"
      data-floating={floating || undefined}
      data-copied={done || undefined}
      aria-label={done ? 'Copied' : 'Copy the code'}
      title={done ? 'Copied' : 'Copy'}
      onClick={onClick}
    >
      {icon}
    </button>
  )
}
