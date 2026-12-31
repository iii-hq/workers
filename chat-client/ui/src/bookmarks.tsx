/** The links that stand over a conversation, for everyone in it: under its header, and in its details. */

import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  Input,
  ListItem,
  uiClasses,
} from '@iii-dev/console-ui'
import { copyText, errorCode } from '@iii-dev/console-ui/format'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import {
  ChevronDown,
  Ellipsis,
  ExternalLink,
  Globe,
  Hash,
  Link,
  LoaderCircle,
  PenLine,
  Plus,
  Trash2,
  X,
} from '@iii-workers/icons'
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { Bookmark, Conversation } from './api'
import { Tile } from './bits'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { Group } from './invites'
import { asLink, hostOfLink, MOST_BOOKMARKS, readLink, storedAt, withBookmark } from './links'
import { useMenuPress } from './press'
import { type Screen, useScreen } from './screen'

/** Whether this person can change them: whoever writes here can, on a server that takes them. */
export const canBookmark = ({ status, outside }: Screen, c: Conversation) =>
  c.member && !c.archived && !c.blocked && !outside && status.can.bookmarks

const setBookmarks = (
  { model }: Screen,
  c: Conversation,
  bookmarks: readonly Bookmark[],
  before: readonly Bookmark[],
) => model.call('conversation::bookmarks', { conversation: c.id, bookmarks, before })

function Glyph({ url }: { url: string }) {
  if (readLink(url)) return <Hash size={16} />
  return /^https?:/i.test(url) ? <Globe size={16} /> : <Link size={16} />
}

/** Opens what it leads to: a place in the chat here, a file in Storage, a page of the web in a tab of its own. */
function useOpen() {
  const { openLink, host } = useScreen()
  return (url: string) => {
    const place = readLink(url)
    if (place) return openLink(place)
    const file = storedAt(url)
    if (file && host.panels) host.panels.open({ pageId: 'storage-manager', context: file })
    else window.open(url, '_blank', 'noopener,noreferrer')
  }
}

/** What can be done with one. */
function BookmarkMenu({
  conversation: c,
  bookmark: b,
  align = 'start',
  onEdit,
}: {
  conversation: Conversation
  bookmark: Bookmark
  align?: 'start' | 'end'
  onEdit: () => void
}) {
  const screen = useScreen()
  const open = useOpen()
  return (
    <DropdownMenuContent align={align} className="tc-menu">
      <DropdownMenuItem onSelect={() => open(b.url)}>
        <ExternalLink size={16} /> Open
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => void copyText(b.url)}>
        <Link size={16} /> Copy link
      </DropdownMenuItem>
      {canBookmark(screen, c) ? (
        <>
          <DropdownMenuSeparator />
          <DropdownMenuItem onSelect={onEdit}>
            <PenLine size={16} /> Edit
          </DropdownMenuItem>
          <DropdownMenuItem
            onSelect={() => {
              const rest = c.bookmarks.filter((other) => other !== b)
              void screen.act(() => setBookmarks(screen, c, rest, c.bookmarks))
            }}
          >
            <Trash2 size={16} /> Remove
          </DropdownMenuItem>
        </>
      ) : null}
    </DropdownMenuContent>
  )
}

/** The dialog that is open: for a new one, or for one there is. */
type Asked = { bookmark: Bookmark | null } | null

function useDialog(c: Conversation): { ask: (bookmark: Bookmark | null) => void; dialog: ReactNode } {
  const [asked, setAsked] = useState<Asked>(null)
  return {
    ask: (bookmark) => setAsked({ bookmark }),
    dialog: asked ? <BookmarkDialog bookmark={asked.bookmark} conversation={c} onClose={() => setAsked(null)} /> : null,
  }
}

function Mark({
  bookmark: b,
  conversation,
  hidden,
  onEdit,
}: {
  bookmark: Bookmark
  conversation: Conversation
  /** There is no room for it: it stands in the menu after the others. */
  hidden: boolean
  onEdit: () => void
}) {
  const [menu, setMenu] = useState(false)
  const open = useOpen()
  const press = useMenuPress(() => setMenu(true))
  return (
    <span className="tc-marks__one" data-hidden={hidden ? '' : undefined} data-mark="">
      <button
        {...press}
        aria-haspopup="menu"
        className="tc-mark"
        data-open={menu ? '' : undefined}
        onClick={() => open(b.url)}
        title={`${b.title}\n${b.url}`}
        type="button"
      >
        <Glyph url={b.url} />
        <span>{b.title}</span>
      </button>
      <DropdownMenu onOpenChange={setMenu} open={menu}>
        <DropdownMenuTrigger aria-hidden className="tc-marks__from" tabIndex={-1} />
        {menu ? <BookmarkMenu bookmark={b} conversation={conversation} onEdit={onEdit} /> : null}
      </DropdownMenu>
    </span>
  )
}

export function BookmarksBar({ conversation: c }: { conversation: Conversation }) {
  const screen = useScreen()
  const open = useOpen()
  const { ask, dialog } = useDialog(c)
  const row = useRef<HTMLDivElement>(null)
  const [fit, setFit] = useState(c.bookmarks.length)
  const count = c.bookmarks.length
  // What does not fit goes to a second line, which nobody sees: those are counted.
  // biome-ignore lint/correctness/useExhaustiveDependencies: another title takes another room
  useLayoutEffect(() => {
    const line = row.current
    if (!line) return
    const measure = () => {
      const marks = [...line.querySelectorAll<HTMLElement>('[data-mark]')]
      setFit(marks.filter((mark) => mark.offsetTop === marks[0].offsetTop).length)
    }
    measure()
    const watch = new ResizeObserver(measure)
    watch.observe(line)
    return () => watch.disconnect()
  }, [count, c.bookmarks])
  if (count === 0) return null
  const rest = c.bookmarks.slice(fit)
  return (
    <nav aria-label="Bookmarks" className="tc-marks">
      {dialog}
      <div className="tc-marks__row" ref={row}>
        {c.bookmarks.map((b, i) => (
          <Mark bookmark={b} conversation={c} hidden={i >= fit} key={`${i} ${b.url}`} onEdit={() => ask(b)} />
        ))}
      </div>
      {rest.length > 0 ? (
        <DropdownMenu>
          <DropdownMenuTrigger className="tc-mark tc-marks__more">
            <span>{rest.length} more</span>
            <ChevronDown size={16} />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="tc-menu">
            {rest.map((b, i) => (
              <DropdownMenuItem key={`${i} ${b.url}`} onSelect={() => open(b.url)}>
                <Glyph url={b.url} /> <span className="tc-menu__name">{b.title}</span>
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
      {canBookmark(screen, c) && count < MOST_BOOKMARKS ? (
        <IconButton label="Add a bookmark" onClick={() => ask(null)} size="xs">
          <Plus size={16} />
        </IconButton>
      ) : null}
    </nav>
  )
}

/** A change that went out later and was not taken: why, and the links that were typed, until the person puts it away. */
export function BookmarksRefused({ conversation: c }: { conversation: Conversation }) {
  const screen = useScreen()
  const [copied, setCopied] = useState(false)
  const refused = c.bookmarks_refused
  if (!refused) return null
  const { reason, links } = refused
  const copy = async () => {
    if (!(await copyText(links.map((b) => b.url).join('\n'))))
      throw new Error('This browser did not let them be copied.')
    setCopied(true)
  }
  return (
    <div className="tc-refused" role="status">
      <p>
        <strong>Your change to the bookmarks was not saved.</strong> {reason}
        {links.map((b, i) => (
          <span key={`${i} ${b.url}`} title={b.url}>
            {b.title}
          </span>
        ))}
      </p>
      {links.length > 0 ? (
        <Button onClick={() => void screen.act(copy)} size="sm" variant="secondary">
          {copied ? 'Copied' : links.length > 1 ? 'Copy links' : 'Copy link'}
        </Button>
      ) : null}
      <IconButton
        label="Put away"
        onClick={() => void screen.act(() => setBookmarks(screen, c, c.bookmarks, c.bookmarks))}
        size="sm"
      >
        <X size={16} />
      </IconButton>
    </div>
  )
}

/** All of them, one under the other, where each has its menu in sight. */
export function BookmarksGroup({ conversation: c }: { conversation: Conversation }) {
  const screen = useScreen()
  const open = useOpen()
  const { conversations } = screen
  const { ask, dialog } = useDialog(c)
  const can = canBookmark(screen, c)
  if (!can && c.bookmarks.length === 0) return null
  const about = (url: string) => {
    const place = readLink(url)
    const there = place && conversations.find((other) => other.id === place.conversation)
    if (there) return there.kind === 'direct' ? there.title : `#${there.title}`
    return hostOfLink(url)
  }
  return (
    <Group
      action={
        can ? (
          <Button
            disabled={c.bookmarks.length >= MOST_BOOKMARKS}
            onClick={() => ask(null)}
            size="sm"
            variant="secondary"
          >
            <Plus size={16} /> Add
          </Button>
        ) : null
      }
      title="Bookmarks"
    >
      {dialog}
      {c.bookmarks.length === 0 ? (
        <p className="tc-panel__faint">A link that everyone here finds over the messages.</p>
      ) : (
        <ul className="tc-people">
          {c.bookmarks.map((b, i) => (
            <li key={`${i} ${b.url}`}>
              <ListItem
                className="tc-person"
                description={about(b.url)}
                label={b.title}
                leading={
                  <Tile>
                    <Glyph url={b.url} />
                  </Tile>
                }
                onClick={() => open(b.url)}
                title={b.url}
              />
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <IconButton label={`${b.title}: more`} size="sm">
                    <Ellipsis size={16} />
                  </IconButton>
                </DropdownMenuTrigger>
                <BookmarkMenu align="end" bookmark={b} conversation={c} onEdit={() => ask(b)} />
              </DropdownMenu>
            </li>
          ))}
        </ul>
      )}
    </Group>
  )
}

/** The title of the page behind a link, once the link stands still. Not every worker can tell it. */
function useTitleOf(url: string | null) {
  const { model } = useScreen()
  const wanted = useDebounce(url, 400)
  const [found, setFound] = useState<{ url: string; title: string } | null>(null)
  useEffect(() => {
    if (!wanted) return
    let stale = false
    const set = (title: string) => !stale && setFound({ url: wanted, title })
    model.call<{ title?: string } | null>('preview::get', { url: wanted }).then(
      (page) => set(typeof page?.title === 'string' ? page.title.slice(0, 100) : ''),
      () => set(''),
    )
    return () => {
      stale = true
    }
  }, [model, wanted])
  return { title: found && found.url === url ? found.title : '', busy: url !== null && found?.url !== url }
}

function BookmarkDialog({
  conversation: c,
  bookmark,
  onClose,
}: {
  conversation: Conversation
  /** The one that is changed; without it a new one is made. */
  bookmark: Bookmark | null
  onClose: () => void
}) {
  const screen = useScreen()
  const [typed, setTyped] = useState(bookmark?.url ?? '')
  /** Null until the person writes one of their own. */
  const [title, setTitle] = useState<string | null>(bookmark?.title ?? null)
  // The list as the person saw it. When it is another by the time they press, they are told, and it is that one then.
  const [seen, setSeen] = useState<readonly Bookmark[] | null>(c.bookmarks)
  const { busy, error, submit } = useSubmit(onClose)
  const url = asLink(typed)
  const page = useTitleOf(title === null && url && /^https?:/i.test(url) && !readLink(url) ? url : null)
  const save = async () => {
    if (!url) return
    const item = { title: (title ?? page.title).trim(), url }
    const list = seen ?? c.bookmarks
    try {
      await setBookmarks(screen, c, withBookmark(list, bookmark, item), list)
    } catch (error) {
      if (errorCode(error) === 'CHANGED_MEANWHILE') setSeen(null)
      throw error
    }
  }
  return (
    <FormDialog
      about="It stands over the conversation, for everyone in it."
      onClose={onClose}
      onSubmit={submit(save)}
      title={bookmark ? 'Edit bookmark' : 'Add a bookmark'}
    >
      <Field
        hint={
          typed.trim() && !url ? (
            <span className="tc-panel__faint" data-wrong="" role="status">
              This is not a link.
            </span>
          ) : undefined
        }
        label="Link"
      >
        {(id) => (
          <Input
            aria-invalid={typed.trim() !== '' && !url}
            autoComplete="off"
            autoFocus={!bookmark}
            id={id}
            maxLength={2048}
            onChange={setTyped}
            placeholder="https://"
            value={typed}
          />
        )}
      </Field>
      <Field
        hint={title === null && page.title ? 'Taken from the page. You can write another.' : undefined}
        label="Title"
      >
        {(id) => (
          <span className="tc-title">
            <Input
              autoComplete="off"
              autoFocus={!!bookmark}
              id={id}
              maxLength={100}
              onChange={setTitle}
              placeholder={url ? hostOfLink(url) : undefined}
              value={title ?? page.title}
            />
            {page.busy ? <LoaderCircle aria-hidden className={`${uiClasses.spin} tc-title__busy`} size={16} /> : null}
          </span>
        )}
      </Field>
      <Foot
        busy={busy}
        busyLabel="Saving…"
        disabled={!url}
        error={error}
        label={bookmark ? 'Save' : 'Add bookmark'}
        onCancel={onClose}
      />
    </FormDialog>
  )
}
