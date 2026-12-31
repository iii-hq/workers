import { errorCode } from '@iii-dev/console-ui/format'
import type { IiiClient } from '../iii-client'
import { chooseThemes, chosenTheme } from './colors'
import {
  type AddedTheme,
  addedThemes,
  areInstalled,
  deleteHere,
  MOST_THEMES,
  type NotKept,
  parseThemes,
  saveHere,
  takeOver,
  textOf,
  withTheme,
} from './library'
import type { Mode } from './palette'
import { LONGEST, themeIdFrom } from './theme-name'

/**
 * The added themes on the server: the ADE worker keeps them for every browser
 * of this installation (`ade/src/functions/themes.rs`). Which one is chosen
 * follows the person as well (`colors.ts`).
 *
 * Until the worker has answered once, and with one that keeps no themes,
 * saving goes into this browser. What is there moves over, once, as soon as
 * the server is.
 */
type Server = Pick<IiiClient, 'call'>
let server: Server | null = null
/** A person waits for it. */
const SOON = { timeoutMs: 10_000 }

/** Counts saves as they start and as they end: a list read meanwhile may be
 *  from before one, and would take it off the page again. */
let writes = 0

async function write(
  name: 'save' | 'delete',
  payload: Record<string, unknown>,
): Promise<NotKept | null> {
  writes += 1
  try {
    await server?.call(`ade::themes::${name}`, payload, SOON)
    return null
  } catch (error) {
    return errorCode(error) === 'THEMES_TOO_MANY' ? 'too many' : 'not reached'
  } finally {
    writes += 1
  }
}

/** While this browser's themes move to the server: a save waits for that, or
 *  the list that comes back would be from before it. */
let moving: Promise<unknown> | null = null

/** Add a theme, or put it in the place of the one with its id. Says why where
 *  that failed, and changed nothing. */
export async function saveTheme(theme: AddedTheme): Promise<NotKept | null> {
  await moving
  const themes = addedThemes()
  const isNew = !themes.some(({ id }) => id === theme.id)
  const kept = themes.filter(({ offered }) => !offered).length
  if (isNew && kept >= MOST_THEMES) return 'too many'
  if (!server) return areInstalled() ? 'not reached' : saveHere(theme)
  const failed = await write('save', { theme })
  if (!failed) takeOver(withTheme(addedThemes(), theme))
  return failed
}

export async function deleteTheme(id: string): Promise<NotKept | null> {
  await moving
  if (!server) return areInstalled() ? 'not reached' : deleteHere(id)
  const failed = await write('delete', { id })
  if (!failed) takeOver(addedThemes().filter((theme) => theme.id !== id))
  return failed
}

const colorsOf = ({ light, dark }: AddedTheme) => textOf({ light, dark })

/**
 * Bring this browser's themes to the server. One whose place is taken there by
 * another theme goes by the next free name, and stays chosen. A move that
 * stopped half-way is taken up again, also by another tab: what is there
 * already, under its own name or as a copy, isn't sent twice. Until all of it
 * is there, this browser's list and choice stay as they are.
 */
async function moveIn(to: Server, there: AddedTheme[]): Promise<void> {
  const all = [...there]
  const ids = new Map<string, string>()
  const mine = addedThemes()
  const at = (id: string) => all.find((one) => one.id === id)
  for (const theme of mine) {
    const differs = (one?: AddedTheme) =>
      one !== undefined && colorsOf(one) !== colorsOf(theme)
    let moved = theme
    for (let number = 2; differs(at(moved.id)); number += 1) {
      const end = ` ${number}`
      const start = [...theme.name].slice(0, LONGEST - end.length)
      const name = start.join('').trim() + end
      const id = themeIdFrom(name)
      // Nor the place of one that hasn't moved yet.
      if (mine.some((one) => one.id === id && differs(one))) continue
      moved = { ...theme, id, name }
    }
    if (!at(moved.id)) {
      await to.call('ade::themes::save', { theme: moved }, SOON)
      all.push(moved)
    }
    ids.set(theme.id, moved.id)
  }
  takeOver(all)
  const moved = (mode: Mode) => {
    const chosen = chosenTheme(mode)
    const id = ids.get(chosen)
    return id === chosen ? undefined : id
  }
  chooseThemes({ light: moved('light'), dark: moved('dark') })
}

/** A theme an agent wants to show in the windows that have its chat open. */
export interface AgentChange {
  id: string
  session_id: string
  theme_id: string
}

/** Read the server's themes, and what an agent wants to show right now. Fails
 *  where the worker keeps none; the browser's stay as they are. */
export async function readInstallation(
  from: Server,
): Promise<AgentChange | null> {
  for (;;) {
    const before = writes
    const answer = await from.call<{
      themes?: unknown
      change?: AgentChange
    }>('ade::themes::read', {})
    const there = parseThemes(answer.themes)
    if (!areInstalled()) {
      const move = moveIn(from, there)
      const over = move.catch(() => {})
      moving = over
      try {
        await move
      } finally {
        if (moving === over) moving = null
      }
      // Read again: now the list has them.
      continue
    }
    if (writes !== before) continue
    server = from
    takeOver(there)
    return answer.change ?? null
  }
}

/** Test seam: as before the server was reached. */
export function forgetServerForTest(): void {
  server = null
  moving = null
}
