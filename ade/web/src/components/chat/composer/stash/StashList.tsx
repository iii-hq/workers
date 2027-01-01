// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { Bookmark, Paperclip, X } from '@iii-workers/icons'
import { type RefObject, useEffect, useEffectEvent, useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { deriveTitle } from '@/hooks/use-conversations'
import { shortcutChord } from '@/lib/keybindings/chord'
import type { StashRow } from '@/lib/prompt-stash'
import { formatRelative } from '@/lib/relative-age'
import { cn } from '@/lib/utils'
import { MenuFrame } from '../tiptap/MenuFrame'
import type { ComposerStash } from './use-composer-stash'

const BADGE = '[data-stash-badge]'

/** "Stash 2" at the composer's upper edge, while there is something in it. */
export function StashBadge({ stash }: { stash: ComposerStash }) {
  const { rows, open, toggle } = stash
  if (rows.length === 0) return null
  return (
    <Button
      variant="ghost"
      size="sm"
      data-stash-badge=""
      aria-expanded={open}
      aria-label={`Stashed prompts: ${rows.length}. ${open ? 'Close' : 'Open'} the stash.`}
      className="ml-auto shrink-0 pointer-coarse:min-h-11"
      // The caret stays in the draft.
      onPointerDown={(event) => event.preventDefault()}
      onClick={toggle}
    >
      <Bookmark aria-hidden />
      Stash
      <span className="text-ink-faint tabular-nums">{rows.length}</span>
    </Button>
  )
}

/**
 * The focus can stay in the draft, so this says where the list is. On the page
 * before the list opens: a screen reader reads what changes.
 */
export function StashStatus({ stash }: { stash: ComposerStash }) {
  const { open, active, rows } = stash
  return (
    <p role="status" className="sr-only">
      {!open
        ? null
        : active
          ? `${stashSnippet(active)}, ${rows.indexOf(active) + 1} of ${rows.length} in the stash. Enter restores it, Escape closes.`
          : 'The stash is empty.'}
    </p>
  )
}

/** One line of what is in it. */
export function stashSnippet({ readable, text, files }: StashRow): string {
  if (!readable) return 'Made by a newer version. Reload the page to use it.'
  return text ? deriveTitle(text) : files.map(({ name }) => name).join(', ')
}

/**
 * The stashed prompts, over the composer. The caret can stay in the draft: an
 * open list hears its keys before the editor does.
 */
export function StashList({
  stash,
  shellRef,
  frameRef,
  inDraft,
}: {
  stash: ComposerStash
  shellRef: RefObject<HTMLElement | null>
  frameRef: RefObject<HTMLElement | null>
  /** Something is written in the box. */
  inDraft: boolean
}) {
  const { rows, refused, active, pick, deleted, restore, remove } = stash
  const { undoRemove, close } = stash
  const listRef = useRef<HTMLDivElement>(null)

  const onKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (event.isComposing || event.keyCode === 229) return
    const target = event.target as Element
    const inList = listRef.current?.contains(target) ?? false
    const inShell = shellRef.current?.contains(target) ?? false
    if (!inList && !inShell && target !== document.body) return
    const take = () => {
      event.preventDefault()
      event.stopPropagation()
    }
    if (event.key === 'Escape') {
      take()
      return close()
    }
    // The other buttons of the composer and of a row keep their keys.
    const button = target.closest('button')
    if (button && !button.matches(`${BADGE}, [data-stash-restore]`)) return
    const chord = event.metaKey || event.ctrlKey
    if (event.shiftKey || event.altKey) return
    // In a draft it deletes a word or a line there.
    const deletes = event.key === 'Backspace' && (inList || !inDraft)
    if (deletes && chord && active?.readable) {
      take()
      if (!event.repeat) remove(active.id)
      return
    }
    if (chord) return
    const step =
      event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
    if (step !== 0 && active) {
      take()
      const next = (rows.indexOf(active) + step + rows.length) % rows.length
      pick(rows[next].id)
      const row = listRef.current?.querySelectorAll<HTMLElement>(
        '[data-stash-restore]',
      )[next]
      row?.scrollIntoView?.({ block: 'nearest' })
      if (inList) row?.focus({ preventScroll: true })
      return
    }
    if (event.key === 'Enter' && active) {
      take()
      if (!event.repeat && active.readable) restore(active.id)
    }
  })
  const onPointerDown = useEffectEvent((event: PointerEvent) => {
    const target = event.target as Element
    if (listRef.current?.contains(target)) return
    // This composer's own badge closes the list itself.
    if (shellRef.current?.contains(target) && target.closest(BADGE)) return
    close()
  })
  useEffect(() => {
    const key = (event: KeyboardEvent) => onKeyDown(event)
    const pointer = (event: PointerEvent) => onPointerDown(event)
    // Whoever writes on is done with the list.
    const shell = shellRef.current
    window.addEventListener('keydown', key, true)
    document.addEventListener('pointerdown', pointer, true)
    shell?.addEventListener('beforeinput', close, true)
    shell?.addEventListener('paste', close, true)
    return () => {
      window.removeEventListener('keydown', key, true)
      document.removeEventListener('pointerdown', pointer, true)
      shell?.removeEventListener('beforeinput', close, true)
      shell?.removeEventListener('paste', close, true)
    }
  }, [shellRef, close])

  const keys = shortcutChord('composer.stash')
  return (
    <MenuFrame frameRef={frameRef}>
      <div ref={listRef} className="flex min-h-0 flex-col" data-stash-list="">
        <div className="flex shrink-0 items-baseline justify-between gap-3 px-3 pt-2.5 pb-1">
          <span className="text-sm font-medium text-foreground">Stash</span>
          <span className="text-xs text-muted-foreground">
            Kept in this browser
          </span>
        </div>
        {rows.length === 0 ? (
          <p className="px-3 pt-1 pb-3 text-pretty text-muted-foreground">
            {refused
              ? `This browser keeps no stash: ${refused}.`
              : `Nothing stashed yet.${keys ? ` Press ${keys} with a prompt in the box to put it aside.` : ''}`}
          </p>
        ) : (
          <ul aria-label="Stashed prompts" className="overflow-y-auto py-1">
            {rows.map((row) => (
              <li
                key={row.id}
                data-highlighted={row === active || undefined}
                className={cn(
                  'relative mx-1 flex min-h-control-md items-center gap-2 rounded-sm px-2 pointer-coarse:min-h-11',
                  row === active && 'bg-surface-hover',
                )}
                onMouseMove={() => pick(row.id)}
                onFocus={() => pick(row.id)}
              >
                <Pressable
                  dir="auto"
                  data-stash-restore=""
                  disabled={!row.readable}
                  aria-label={`Restore stashed prompt: ${stashSnippet(row)}`}
                  // The whole row is the button, but for the one that deletes.
                  className="min-w-0 flex-1 cursor-pointer truncate text-start outline-none before:absolute before:inset-0 before:rounded-sm focus-visible:before:ring-2 focus-visible:before:ring-ring focus-visible:before:ring-inset focus-visible:ring-0 disabled:text-muted-foreground disabled:opacity-100"
                  onPointerDown={(event) => event.preventDefault()}
                  onClick={() => restore(row.id)}
                >
                  {stashSnippet(row)}
                </Pressable>
                {row.files.length > 0 ? (
                  <span
                    className="flex shrink-0 items-center gap-1 text-xs text-muted-foreground"
                    title={row.files.map(({ name }) => name).join(', ')}
                  >
                    <Paperclip aria-hidden className="size-4" />
                    {row.files.length}
                  </span>
                ) : null}
                <time
                  dateTime={new Date(row.at).toISOString()}
                  className="shrink-0 text-xs text-muted-foreground tabular-nums"
                >
                  {formatRelative(row.at)}
                </time>
                {row.readable ? (
                  <IconButton
                    label="Delete stashed prompt"
                    tooltip={false}
                    size="sm"
                    className="z-10"
                    onPointerDown={(event) => event.preventDefault()}
                    onClick={() => remove(row.id)}
                  >
                    <X aria-hidden />
                  </IconButton>
                ) : null}
              </li>
            ))}
          </ul>
        )}
        <div role="status">
          {deleted.length > 0 ? (
            <div className="flex items-center justify-between gap-2 border-t border-border py-1 pr-1 pl-3 text-muted-foreground">
              {deleted.length === 1 ? 'Deleted' : `${deleted.length} deleted`}
              <Button variant="ghost" size="sm" onClick={undoRemove}>
                Undo
              </Button>
            </div>
          ) : null}
        </div>
      </div>
    </MenuFrame>
  )
}
