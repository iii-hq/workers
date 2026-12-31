'use client'

import { ArrowRight } from '@iii-workers/icons'
import { useState } from 'react'
import { track } from '@/lib/analytics'
import { IDEAS, ideaOf } from '@/lib/ideas'
import { Figure } from './figure'

const PLAYGROUND = '/components/playground'

/** Takes what somebody wants to see to the playground. The words go in the address's fragment: no server reads them. */
export function AskBox() {
  const [text, setText] = useState('')
  const go = (ask: string) => {
    if (ask.trim()) track('playground_asked', { idea: ideaOf(ask) })
    window.location.href = ask.trim() ? `${PLAYGROUND}#ask=${encodeURIComponent(ask.trim())}` : PLAYGROUND
  }
  return (
    <div className="ask">
      <ul className="ideas">
        {IDEAS.map((idea, i) => (
          <li key={idea.title}>
            <button type="button" className={`idea h-${idea.hue}`} onClick={() => go(idea.ask)}>
              <b>{idea.title}</b>
              <span>{idea.ask}</span>
              <Figure className="idea-fig" delay={i * 0.6} />
            </button>
          </li>
        ))}
      </ul>
      <form
        className="ask-box"
        onSubmit={(e) => {
          e.preventDefault()
          go(text)
        }}
      >
        <textarea
          aria-label="What do you want to see?"
          placeholder="Or say it in your own words"
          rows={2}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault()
              go(text)
            }
          }}
        />
        <button type="submit" className="btn btn-main">
          Build it
          <ArrowRight size={18} aria-hidden />
        </button>
      </form>
      <p className="ask-fine">
        It runs in this tab, on your own Anthropic, OpenAI or DeepSeek key. The key goes from your browser to them, and
        to nobody else. No key? Each of these four has a run whose model side was written in advance.
      </p>
    </div>
  )
}
