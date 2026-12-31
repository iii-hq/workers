/**
 * The keyboard-shortcuts reference, generated from the registry so it
 * cannot drift from what the keys actually do. Each chord is spelled for
 * the reader's keyboard and set in key caps; the groups are the registry's
 * own, ordered from "anywhere" to "inside the palette".
 */

import { Keyboard } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { KeyHint } from '@/components/ui/KeyHint'
import { useSaveKeys } from '@/hooks/use-own-keys'
import { type Platform, shortcutPlatform } from '@/lib/keybindings/bindings'
import { useOwnKeys } from '@/lib/keybindings/own-keys'
import {
  bindingsFor,
  type KeybindingDefinition,
  keybindingGroups,
  resolveBindings,
} from '@/lib/keybindings/registry'
import { actionOf, usePageCommands } from '@/lib/page-commands'
import { ShortcutKeys, unreadText } from './ShortcutKeys'

/** Reading order, and a line under each heading saying where the keys
 *  work. A group the registry adds later lands at the end, undescribed. */
const GROUPS: ReadonlyArray<{ group: string; detail: string }> = [
  { group: 'ADE', detail: 'From anywhere in the console' },
  { group: 'Chat', detail: 'Start and switch chats, from anywhere' },
  { group: 'Go to', detail: 'Jump straight to a page' },
  { group: 'Workspace', detail: 'Tabs and the panels inside them' },
  { group: 'Search', detail: 'While the ⌘K palette is open' },
]

export function orderedShortcutGroups(
  platform: Platform,
): Array<{ group: string; detail: string; entries: KeybindingDefinition[] }> {
  const byGroup = new Map(
    keybindingGroups().map(([group, entries]) => [
      group,
      entries.filter(
        (entry) => resolveBindings(entry.bindings, platform).length > 0,
      ),
    ]),
  )
  const ordered = GROUPS.filter(({ group }) => byGroup.has(group)).map(
    ({ group, detail }) => ({
      group,
      detail,
      entries: byGroup.get(group) ?? [],
    }),
  )
  for (const [group, entries] of byGroup) {
    if (GROUPS.some((known) => known.group === group)) continue
    ordered.push({ group, detail: '', entries })
  }
  return ordered.filter(({ entries }) => entries.length > 0)
}

export interface ShortcutsDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
}

interface ShortcutRow {
  id: string
  title: string
  bindings: readonly string[]
  digitIndex?: boolean
  /** The palette's keys belong to its list, as the arrows do. */
  fixed?: boolean
  /** Commands with one key are one row, as Archive and Unarchive are. */
  commands?: string[]
}

interface PaneShortcut extends ShortcutRow {
  commands: string[]
}

/** What the open pages offer while their pane has the keyboard, each once. */
function usePaneShortcuts(
  platform: Platform,
): Array<{ page: string; entries: PaneShortcut[] }> {
  const commands = usePageCommands()
  const pages = new Map<string, Map<string, PaneShortcut>>()
  for (const entry of commands) {
    if (entry.paneId === undefined) continue
    const page = entry.pageTitle ?? entry.pageId
    const rows = pages.get(page) ?? new Map<string, PaneShortcut>()
    pages.set(page, rows)
    const { shortcut, title } = entry.command
    const byDefault =
      typeof shortcut === 'string' || shortcut === undefined
        ? shortcut
        : resolveBindings(shortcut, platform).join(' or ')
    const action = actionOf(entry.pageId, entry.command.id)
    const row = rows.get(byDefault || action)
    if (row?.commands.includes(action)) continue
    if (row) {
      row.commands.push(action)
      row.title += `, ${title}`
    } else
      rows.set(byDefault || action, {
        id: action,
        title,
        bindings: entry.bindings,
        commands: [action],
      })
  }
  return [...pages].map(([page, rows]) => ({
    page,
    entries: [...rows.values()],
  }))
}

export function ShortcutsDialog({ open, onOpenChange }: ShortcutsDialogProps) {
  const platform = shortcutPlatform()
  const own = useOwnKeys()
  const save = useSaveKeys()
  const panes = usePaneShortcuts(platform)
  const offered = panes.flatMap(({ entries }) => entries)
  const change = (id: string, keys: readonly string[] | null) => {
    const { commands = [id] } = offered.find((row) => row.id === id) ?? {}
    for (const command of commands) save?.(command, keys)
  }
  const groups: Array<{
    group: string
    detail: string
    entries: readonly ShortcutRow[]
  }> = [
    ...orderedShortcutGroups(platform).map(({ entries, ...group }) => ({
      ...group,
      entries: entries.map(({ id, title, digitIndex, scope }) => ({
        id,
        title,
        digitIndex,
        bindings: bindingsFor(id, platform),
        fixed: scope !== 'global',
      })),
    })),
    ...panes.map(({ page, entries }) => ({
      group: `In ${page}`,
      detail: 'While its panel has the keyboard',
      entries,
    })),
  ]
  const noteOf = ({ id, commands = [id], fixed }: ShortcutRow) => {
    if (fixed)
      return own[id] && 'These keys are fixed. The settings can’t change them.'
    const unread = commands.flatMap(
      (command) => own[command]?.unread?.[platform] ?? [],
    )
    return unread.length > 0 ? unreadText([...new Set(unread)]) : undefined
  }
  // A page that isn't open has no row, and a mistyped name never gets one.
  const listed = new Set(
    groups.flatMap(({ entries }) =>
      entries.flatMap(({ id, commands = [id] }) => commands),
    ),
  )
  const withoutRow = Object.entries(own).flatMap(([id, keys]) =>
    listed.has(id) || !keys.unread?.[platform]
      ? []
      : [{ id, unread: keys.unread[platform] }],
  )
  const opens = bindingsFor('app.shortcuts', platform)[0]
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex max-h-[min(46rem,calc(100dvh-2rem))] flex-col gap-0 p-0 [--dialog-max-width:46rem]">
        <DialogHeader className="flex-row items-start gap-3 border-b border-border px-5 py-4 pr-14">
          <span
            aria-hidden
            className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground"
          >
            <Keyboard className="size-4" />
          </span>
          <div className="flex min-w-0 flex-col gap-1">
            <DialogTitle>Keyboard shortcuts</DialogTitle>
            <DialogDescription>
              Every shortcut in the ADE, spelled for your keyboard.
              {opens ? (
                <>
                  {' '}
                  Press{' '}
                  <KeyHint
                    binding={opens}
                    platform={platform}
                    className="align-text-bottom"
                    tone="sheet"
                  />{' '}
                  anywhere to open this list.
                </>
              ) : null}
            </DialogDescription>
          </div>
        </DialogHeader>

        {/* Focusable so the arrow keys scroll it when the list is taller
 than the dialog. */}
        <div
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the scrolling region must be reachable by keyboard
          tabIndex={0}
          className="@container min-h-0 flex-1 overflow-y-auto overscroll-contain px-5 py-5 outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
        >
          {withoutRow.map(({ id, unread }) => (
            <p key={id} className="mb-4 px-0.5 text-xs text-alert">
              {id}: {unreadText(unread)}
            </p>
          ))}
          <div className="grid gap-x-6 gap-y-6 @xl:grid-cols-2">
            {groups.map(({ group, detail, entries }) => (
              <section
                key={group}
                aria-labelledby={`shortcuts-${group}`}
                className="min-w-0"
              >
                <div className="mb-2 flex items-baseline justify-between gap-3 px-0.5">
                  <h3
                    id={`shortcuts-${group}`}
                    className="text-body font-medium text-foreground"
                  >
                    {group}
                  </h3>
                  {detail ? (
                    <span className="truncate text-xs text-muted-foreground">
                      {detail}
                    </span>
                  ) : null}
                </div>
                <ul className="divide-y divide-border overflow-hidden rounded-xl bg-card ring-1 ring-card-edge">
                  {entries.map((entry) => (
                    <li
                      key={entry.id}
                      className="flex min-h-9 flex-wrap items-center justify-between gap-x-4 px-3 py-1 text-body"
                    >
                      <span className="min-w-0 flex-1 truncate text-foreground">
                        {entry.title}
                      </span>
                      <ShortcutKeys
                        id={entry.id}
                        title={entry.title}
                        bindings={entry.bindings}
                        platform={platform}
                        digitIndex={entry.digitIndex}
                        own={
                          own[entry.id]?.[platform] !== undefined ||
                          noteOf(entry) !== undefined
                        }
                        note={noteOf(entry)}
                        pages={offered}
                        onChange={entry.fixed || !save ? undefined : change}
                      />
                    </li>
                  ))}
                </ul>
              </section>
            ))}
          </div>
        </div>

        <DialogFooter className="mx-0 mb-0 items-center justify-between gap-3 border-border px-5 py-3">
          <p className="text-xs text-muted-foreground">
            {save
              ? 'Press a row’s keys to change them, on every device with this engine.'
              : 'Rows in the ⌘K palette show their keys too.'}
          </p>
          <DialogClose render={<Button variant="outline" size="sm" />}>
            Done
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
