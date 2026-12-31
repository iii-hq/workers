import { uiClasses } from '@iii-dev/console-ui'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import { Hash, Lock } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useState } from 'react'
import type { Hit, Person } from './api'
import { Avatar, useWhen } from './bits'
import { plain } from './plain'
import { say } from './say'
import { useScreen } from './screen'
import { Row, Section } from './sidebar'

export function Results({ query, onDone }: { query: string; onDone: () => void }) {
  const { model, conversations, people, openConversation, openThread, openDirect, act, outside } = useScreen()
  const when = useWhen()
  const wanted = useDebounce(query, 180)
  const [found, setFound] = useState<{ query: string; hits: Hit[]; error: string | null } | null>(null)
  useEffect(() => {
    let stale = false
    model.call<{ hits: Hit[] }>('message::search', { query: wanted, limit: 40 }).then(
      ({ hits }) => !stale && setFound({ query: wanted, hits, error: null }),
      (e) => !stale && setFound({ query: wanted, hits: [], error: say(e) }),
    )
    return () => {
      stale = true
    }
  }, [model, wanted])
  const starts = useMemo(() => {
    const text = query.toLowerCase().replace(/^[#@]/, '')
    const fits = (words: string) => words.toLowerCase().includes(text)
    const talks = conversations.filter((c) => fits(c.title)).slice(0, 6)
    const direct = new Set(talks.filter((c) => c.kind === 'direct').flatMap((c) => c.people.map((p) => p.name)))
    const others = people
      .filter((p) => !outside && p.active && p.in_chat && !p.me && !direct.has(p.name))
      .filter((p) => fits(p.name) || fits(p.display_name))
      .slice(0, 6)
    return { talks, others }
  }, [conversations, people, query, outside])
  const open = async (hit: Hit) => {
    openConversation(hit.message.conversation, hit.message.thread ?? hit.message.id)
    if (hit.message.thread) openThread(hit.message.thread)
  }
  const person = (p: Person) => (
    <Row
      glyph={<Avatar person={p} size="sm" />}
      key={p.name}
      label={p.display_name}
      onOpen={() => {
        onDone()
        void act(() => openDirect(p.name))
      }}
      selected={false}
    />
  )
  const settled = found?.query === query
  const none = starts.talks.length + starts.others.length === 0 && settled && found.hits.length === 0
  return (
    <>
      {starts.talks.length + starts.others.length > 0 ? (
        <Section title="Go to">
          {starts.talks.map((c) => (
            <Row
              glyph={
                c.kind === 'direct' ? (
                  <Avatar person={c.people.find((p) => p.display_name === c.title) ?? c.people[0]} size="sm" />
                ) : c.kind === 'private' ? (
                  <Lock size={16} />
                ) : (
                  <Hash size={16} />
                )
              }
              key={c.id}
              label={c.title}
              onOpen={() => {
                onDone()
                openConversation(c.id)
              }}
              selected={false}
            />
          ))}
          {starts.others.map(person)}
        </Section>
      ) : null}
      {found && found.hits.length > 0 ? (
        <Section title="Messages">
          {found.hits.map((hit) => (
            <button
              className={`${uiClasses.listItem} tc-hit`}
              key={hit.message.id}
              onClick={() => void open(hit)}
              type="button"
            >
              <Avatar person={hit.message.person} />
              <span className="tc-hit__body">
                <span className="tc-hit__head">
                  <strong>{hit.message.person.display_name}</strong>
                  <span>{hit.kind === 'direct' ? 'direct message' : `#${hit.title}`}</span>
                  <time>{when.short(hit.message.at)}</time>
                </span>
                <span className="tc-hit__text">{snippet(wordsOf(hit.message, query), query)}</span>
              </span>
            </button>
          ))}
        </Section>
      ) : null}
      {found?.error ? <p className="tc-nav__none">{found.error}</p> : null}
      {none && !found.error ? (
        <p className="tc-nav__none">Nothing found for “{query}”. Try fewer or other words.</p>
      ) : null}
    </>
  )
}

/** The words of a message, with the names of its files when one of them is what was found. */
function wordsOf({ text, files }: Hit['message'], query: string): string {
  const words = bare(query).split(/\s+/).filter(Boolean)
  const names = files.map((f) => f.name).filter((name) => !text || words.some((w) => bare(name).includes(w)))
  return [...names, text].filter(Boolean).join(' · ')
}

const bare = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** The part of a message around the first word that was looked for, with the words marked. */
function snippet(source: string, query: string): ReactNode {
  const text = plain(source)
  const words = bare(query).split(/\s+/).filter(Boolean)
  const flat = bare(text)
  // Only then does a place in one text mean the same place in the other.
  if (flat.length !== text.length) return text
  const marks = words
    .flatMap((w) => {
      const at = flat.indexOf(w)
      return at < 0 ? [] : [{ at, end: at + w.length }]
    })
    .sort((a, b) => a.at - b.at)
  if (marks.length === 0) return text
  let at = marks[0].at > 40 ? text.lastIndexOf(' ', marks[0].at - 24) + 1 : 0
  const parts: ReactNode[] = at > 0 ? ['…'] : []
  for (const m of marks) {
    // One word inside another is marked once.
    if (m.at < at) continue
    parts.push(text.slice(at, m.at), <mark key={m.at}>{text.slice(m.at, m.end)}</mark>)
    at = m.end
  }
  return [...parts, text.slice(at)]
}
