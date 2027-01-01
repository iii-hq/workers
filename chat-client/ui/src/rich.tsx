import { memo, type ReactNode, useMemo, useState } from 'react'
import { CodeBlock } from './code'
import { Custom, useTeamEmoji } from './custom'
import { beginningOf } from './fold'
import { LinkChip } from './link-chip'
import { readLink } from './links'
import { calledBy } from './names'
import { type Block, type Inline, inline, type Names, onlyEmoji, parse } from './parse'
import { useScreen } from './screen'
import { shortNames } from './short'

export function useNames(): Names {
  const { people, conversations } = useScreen()
  const emoji = useTeamEmoji()
  return useMemo(
    () => ({
      people: calledBy(people),
      channels: new Set(conversations.filter((c) => c.kind !== 'direct').map((c) => c.title.toLowerCase())),
      emoji: new Set(emoji.map((e) => e.name)),
    }),
    [people, conversations, emoji],
  )
}

function Words({ parts }: { parts: Inline[] }): ReactNode {
  const { people, me, conversations, openConversation, openPerson } = useScreen()
  const emoji = useTeamEmoji()
  return parts.map((part, i) => {
    const key = `${i}-${part.is}`
    switch (part.is) {
      case 'text':
        return part.text
      case 'break':
        return <br key={key} />
      case 'code':
        return <code key={key}>{part.text}</code>
      case 'strong':
        return (
          <strong key={key}>
            <Words parts={part.children} />
          </strong>
        )
      case 'em':
        return (
          <em key={key}>
            <Words parts={part.children} />
          </em>
        )
      case 'del':
        return (
          <del key={key}>
            <Words parts={part.children} />
          </del>
        )
      case 'link': {
        const to = readLink(part.href)
        if (to) return <LinkChip key={key} to={to} />
        return (
          <a href={part.href} key={key} rel="noopener noreferrer" target="_blank" title={part.href}>
            <Words parts={part.children} />
          </a>
        )
      }
      case 'emoji': {
        const own = emoji.find((e) => e.name === part.name)
        return own ? <Custom emoji={own} key={key} /> : part.text
      }
      case 'everyone':
        return (
          <span className="tc-mention" data-me="" key={key}>
            {part.text}
          </span>
        )
      case 'person': {
        const person = people.find((p) => p.name === part.name)
        return (
          <button
            className="tc-mention"
            data-me={person?.name === me?.name ? '' : undefined}
            key={key}
            onClick={() => person && openPerson(person.name)}
            title={person?.display_name}
            type="button"
          >
            @{shortNames(people).get(part.name) ?? part.name}
          </button>
        )
      }
      case 'channel': {
        const channel = conversations.find(
          (c) => c.kind !== 'direct' && c.title.toLowerCase() === part.name.toLowerCase(),
        )
        return (
          <button
            className="tc-mention"
            key={key}
            onClick={() => channel && openConversation(channel.id)}
            type="button"
          >
            {part.text}
          </button>
        )
      }
    }
  })
}

function Blocks({ blocks }: { blocks: Block[] }): ReactNode {
  return blocks.map((block, i) => {
    const key = `${i}-${block.is}`
    switch (block.is) {
      case 'text':
        return (
          <p dir="auto" key={key}>
            <Words parts={block.children} />
          </p>
        )
      case 'heading':
        return (
          <p className="tc-text__heading" dir="auto" key={key}>
            <Words parts={block.children} />
          </p>
        )
      case 'quote':
        return (
          <blockquote key={key}>
            <Blocks blocks={block.blocks} />
          </blockquote>
        )
      case 'code':
        return <CodeBlock code={block.text} key={key} language={block.language} />
      case 'list': {
        const List = block.ordered ? 'ol' : 'ul'
        return (
          <List key={key} {...(block.ordered ? { start: block.start } : {})}>
            {block.items.map((item, j) => (
              <li data-depth={item.depth || undefined} dir="auto" key={`${key}-${j}`}>
                <Words parts={item.children} />
              </li>
            ))}
          </List>
        )
      }
    }
  })
}

/** What somebody wrote, as they meant it. `whole`: who shows it folds it on their own. */
export const Text = memo(function Text({ text, whole }: { text: string; whole?: boolean }) {
  const names = useNames()
  const [all, setAll] = useState(false)
  const begins = useMemo(() => (whole ? null : beginningOf(text)), [text, whole])
  const shown = all ? text : (begins ?? text)
  const blocks = useMemo(() => parse(shown, names), [shown, names])
  const lines = begins === null ? 0 : text.split('\n').length
  return (
    <>
      <div className="tc-text" data-emoji={onlyEmoji(text, names.emoji) ? '' : undefined}>
        <Blocks blocks={blocks} />
      </div>
      {begins === null ? null : (
        <button aria-expanded={all} className="tc-link tc-text__all" onClick={() => setAll(!all)} type="button">
          {all ? 'Show less' : lines > 60 ? `Show all ${lines} lines` : 'Show all'}
        </button>
      )}
    </>
  )
})

/** The same on one line, after a name: for what somebody does. */
export function Line({ text }: { text: string }) {
  const names = useNames()
  return <Words parts={useMemo(() => inline(text, names), [text, names])} />
}
