import { memo, type ReactNode, useMemo } from 'react'
import { CodeBlock } from './code'
import { Custom, useTeamEmoji } from './custom'
import { LinkChip } from './link-chip'
import { readLink } from './links'
import { type Block, type Inline, inline, type Names, onlyEmoji, parse } from './parse'
import { useScreen } from './screen'

export function useNames(): Names {
  const { people, conversations } = useScreen()
  const emoji = useTeamEmoji()
  return useMemo(
    () => ({
      people: new Set(people.map((p) => p.name.toLowerCase())),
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
        const person = people.find((p) => p.name.toLowerCase() === part.name.toLowerCase())
        return (
          <button
            className="tc-mention"
            data-me={person?.name === me?.name ? '' : undefined}
            key={key}
            onClick={() => person && openPerson(person.name)}
            type="button"
          >
            @{person?.display_name ?? part.name}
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

/** What somebody wrote, as they meant it. */
export const Text = memo(function Text({ text }: { text: string }) {
  const names = useNames()
  const blocks = useMemo(() => parse(text, names), [text, names])
  return (
    <div className="tc-text" data-emoji={onlyEmoji(text, names.emoji) ? '' : undefined}>
      <Blocks blocks={blocks} />
    </div>
  )
})

/** The same on one line, after a name: for what somebody does. */
export function Line({ text }: { text: string }) {
  const names = useNames()
  return <Words parts={useMemo(() => inline(text, names), [text, names])} />
}
