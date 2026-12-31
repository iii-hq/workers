/** The emoji that the team added: `:ship_day:` with its picture. */

import { type ReactNode, useEffect, useState } from 'react'
import type { TeamEmoji } from './api'
import { type ChatModel, useChat } from './model'
import { useScreen } from './screen'
import { content } from './transfer'

/** The pictures as addresses that this page made, by file: each is on the screen many times. */
const links = new Map<string, Promise<string>>()

function link(model: ChatModel, emoji: TeamEmoji): Promise<string> {
  const { file } = emoji
  const known = links.get(file.id)
  if (known) return known
  const made = content(model, '', file).then((blob) => URL.createObjectURL(blob))
  links.set(file.id, made)
  made.catch(() => links.delete(file.id))
  return made
}

/** Another team or person: nothing of the one before stays. */
export function forgetPictures(): void {
  for (const made of links.values()) void made.then(URL.revokeObjectURL, () => {})
  links.clear()
}

export const useTeamEmoji = (): readonly TeamEmoji[] => useChat(useScreen().model, (s) => s.emoji)

/** `:ship_day:`, when that is one of the team's. */
export function teamEmoji(all: readonly TeamEmoji[], written: string): TeamEmoji | undefined {
  const name = /^:([a-z0-9_-]{1,32}):$/.exec(written)?.[1]
  return name ? all.find((e) => e.name === name) : undefined
}

/** 20 wide, or as the text around it says. */
export function Custom({ emoji, size }: { emoji: TeamEmoji; size?: number }) {
  const { model } = useScreen()
  const [url, setUrl] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const { id } = emoji.file
  // biome-ignore lint/correctness/useExhaustiveDependencies: the file decides, not the object that describes it
  useEffect(() => {
    let here = true
    setFailed(false)
    link(model, emoji).then(
      (url) => here && setUrl(url),
      () => here && setFailed(true),
    )
    return () => {
      here = false
    }
  }, [model, id])
  const name = `:${emoji.name}:`
  if (failed) return name
  // Its place is kept while it is read: the words after it do not move.
  return (
    <span className="tc-custom" style={size ? { width: size, height: size } : undefined} title={name}>
      {url ? <img alt={name} src={url} /> : null}
    </span>
  )
}

/** An emoji wherever one is chosen: a picture of the team, a letter as it is, or the name of one that is gone. */
export function Glyph({ emoji, size = 16 }: { emoji: string; size?: number }) {
  const own = teamEmoji(useTeamEmoji(), emoji)
  return own ? <Custom emoji={own} size={size} /> : emoji
}

/** Words in one line, with the emoji of the team in them as pictures. */
export function Said({ text }: { text: string }): ReactNode {
  const team = useTeamEmoji()
  if (team.length === 0 || !text.includes(':')) return text
  return text.split(/(:[a-z0-9_-]{1,32}:)/).map((part, i) => {
    const own = teamEmoji(team, part)
    // biome-ignore lint/suspicious/noArrayIndexKey: the pieces are of one text
    return own ? <Custom emoji={own} key={i} size={16} /> : part
  })
}
