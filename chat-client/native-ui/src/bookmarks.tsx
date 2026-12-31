/** The links that stand over a conversation, for everyone in it. */
import {
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createSignal,
  For,
  IconButton,
  iii,
  type JSX,
  onCleanup,
  Row,
  Scroll,
  Sheet,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { asLink, hostOfLink, MOST_BOOKMARKS, readLink, withBookmark } from '../../ui/src/links'
import type { Bookmark, Conversation } from './api'
import { act, call, isError } from './api'
import { openLink } from './links'
import { outside, status } from './state'

/** Whether this person can change them: whoever writes here can, on a server that takes them. */
export const canBookmark = (c: Conversation) =>
  c.member && !c.archived && !c.blocked && !outside() && !!status()?.can.bookmarks
/** Room for one more. */
export const canAdd = (c: Conversation) => canBookmark(c) && c.bookmarks.length < MOST_BOOKMARKS

const set = (c: Conversation, bookmarks: readonly Bookmark[], before: readonly Bookmark[]) =>
  call('conversation::bookmarks', { conversation: c.id, bookmarks, before })

const copy = async (url: string, said: string) => {
  await iii.clipboard.writeText(url)
  iii.ui.toast(said)
}

/** Opens what it leads to: a place in this chat here, a page of the web in the browser. */
function open(url: string): unknown {
  // The app opens no others from here.
  return /^https?:/i.test(url) ? openLink(url) : copy(url, 'Link copied. It opens in the ADE.')
}

/** As much of a title as there is room for: in a chip, 24 letters. */
function cut(title: string, most = 24): string {
  const letters = [...title]
  return letters.length > most
    ? `${letters
        .slice(0, most - 1)
        .join('')
        .trimEnd()}…`
    : title
}

/** The first of them by name, each in a line: what can be done about them stays in sight under it. */
function someOf(links: readonly Bookmark[]): string[] {
  const more = links.length - 3
  return [...links.slice(0, 3).map((b) => cut(b.title, 48)), ...(more > 0 ? [`And ${more} more`] : [])]
}

/** A change that went out later and was not taken: why, and the links that were typed, until the person puts it away. */
const Refused = (props: { conversation: Conversation }) => {
  const c = () => props.conversation
  const links = () => c().bookmarks_refused?.links ?? []
  return (
    <Show when={c().bookmarks_refused}>
      <Column padding={[8, 12]}>
        <Card testTag="bookmarks-refused" tone="warning" padding={[10, 12]} gap={8}>
          <Text role="strong">Your change to the bookmarks was not saved</Text>
          <Text
            testTag="bookmarks-why"
            role="small"
            tone="secondary"
            text={[c().bookmarks_refused?.reason, ...someOf(links())].join('\n')}
          />
          <Row gap={8}>
            <Button
              testTag="copy-refused"
              small
              icon="copy"
              visible={links().length > 0}
              onPress={() =>
                void act(() =>
                  copy(
                    links()
                      .map((b) => b.url)
                      .join('\n'),
                    links().length > 1 ? 'Links copied' : 'Link copied',
                  ),
                )
              }
            >
              {links().length > 1 ? 'Copy links' : 'Copy link'}
            </Button>
            <Button
              testTag="put-away"
              small
              kind="ghost"
              onPress={() => void act(() => set(c(), c().bookmarks, c().bookmarks), `put away ${c().id}`)}
            >
              Put away
            </Button>
          </Row>
        </Card>
      </Column>
    </Show>
  )
}

/** `bar` stands over the messages, where there are some, and `sheet` once in the page; `add` asks for a new one. */
export function useBookmarks(of: () => Conversation | undefined): {
  bar: () => JSX.Element
  sheet: () => JSX.Element
  add: () => void
} {
  const [asked, ask] = createSignal<{ bookmark: Bookmark | null } | null>(null)
  const hold = async (c: Conversation, b: Bookmark) => {
    const actions = [
      ...(canBookmark(c) ? [{ label: 'Edit…', icon: 'pencil' as const, run: () => ask({ bookmark: b }) }] : []),
      { label: 'Copy link', icon: 'copy' as const, run: () => copy(b.url, 'Link copied') },
      ...(canBookmark(c)
        ? [
            {
              label: 'Remove',
              icon: 'trash-2' as const,
              destructive: true,
              run: () =>
                set(
                  c,
                  c.bookmarks.filter((other) => other !== b),
                  c.bookmarks,
                ),
            },
          ]
        : []),
    ]
    const which = await iii.ui.actionMenu(null, {
      title: b.title,
      subtitle: hostOfLink(b.url),
      actions: actions.map(({ run: _, ...a }) => a),
    })
    if (which >= 0) await act(async () => actions[which].run())
  }
  return {
    add: () => ask({ bookmark: null }),
    bar: () => (
      <Show when={of()} keyed={false}>
        {(there) => (
          <Column>
            <Show when={there().bookmarks.length ? there() : undefined} keyed={false}>
              {(c) => (
                <Scroll testTag="bookmarks" axis="horizontal" padding={[8, 12]}>
                  <Row gap={8} align="center">
                    <For each={c().bookmarks}>
                      {(b, i) => (
                        <Chip
                          testTag={`bookmark-${i()}`}
                          icon={readLink(b.url) ? 'hash' : 'link'}
                          text={cut(b.title)}
                          a11yLabel={b.title}
                          onPress={() => void act(async () => open(b.url))}
                          onLongPress={() => void hold(c(), b)}
                        />
                      )}
                    </For>
                    <IconButton
                      testTag="add-bookmark"
                      icon="plus"
                      label="Add a bookmark"
                      size={32}
                      visible={canAdd(c())}
                      onPress={() => ask({ bookmark: null })}
                    />
                  </Row>
                </Scroll>
              )}
            </Show>
            <Refused conversation={there()} />
          </Column>
        )}
      </Show>
    ),
    sheet: () => (
      <Sheet
        testTag="bookmark-sheet"
        open={asked() !== null && !!of()}
        title={asked()?.bookmark ? 'Edit bookmark' : 'Add a bookmark'}
        onDismiss={() => ask(null)}
      >
        <Show when={asked()} keyed>
          {(now: { bookmark: Bookmark | null }) => (
            <Show when={of()} keyed={false}>
              {(c) => <BookmarkForm conversation={c()} bookmark={now.bookmark} onDone={() => ask(null)} />}
            </Show>
          )}
        </Show>
      </Sheet>
    ),
  }
}

function BookmarkForm(props: { conversation: Conversation; bookmark: Bookmark | null; onDone: () => void }) {
  const before = props.bookmark
  const [typed, setTyped] = createSignal(before?.url ?? '')
  /** Null until the person writes one of their own. */
  const [title, setTitle] = createSignal<string | null>(before?.title ?? null)
  const [found, setFound] = createSignal({ url: '', title: '' })
  const [busy, setBusy] = createSignal(false)
  // The list as the person saw it. When it is another by the time they press, they are told, and it is that one then.
  let seen: readonly Bookmark[] | null = props.conversation.bookmarks
  const url = () => asLink(typed())
  const ofPage = () => (found().url === url() ? found().title : '')
  // The title of the page behind the link, once it stands still. Not every worker can tell it.
  createEffect(() => {
    const wanted = url()
    if (title() !== null || !wanted || !/^https?:/i.test(wanted) || readLink(wanted)) return
    const wait = setTimeout(() => {
      call<{ title?: unknown } | null>('preview::get', { url: wanted }).then(
        (page) => typeof page?.title === 'string' && setFound({ url: wanted, title: page.title.slice(0, 100) }),
        () => {},
      )
    }, 400)
    onCleanup(() => clearTimeout(wait))
  })
  const save = async () => {
    const link = url()
    if (!link || busy()) return
    setBusy(true)
    const list = seen ?? props.conversation.bookmarks
    const item = { title: (title() ?? ofPage()).trim(), url: link }
    const saved = await act(async () => {
      try {
        await set(props.conversation, withBookmark(list, before, item), list)
      } catch (error) {
        if (isError(error, 'CHANGED_MEANWHILE')) seen = null
        throw error
      }
    })
    setBusy(false)
    if (saved) props.onDone()
  }
  return (
    <Column gap={14} padding={[0, 0, 12, 0]}>
      <TextField
        testTag="bookmark-link"
        label="Link"
        keyboard="url"
        leadingIcon="link"
        placeholder="https://"
        autocorrect={false}
        autofocus={!before}
        error={typed().trim() && !url() ? 'This is not a link.' : null}
        value={typed()}
        onChange={setTyped}
      />
      <TextField
        testTag="bookmark-title"
        label="Title"
        placeholder={url() ? hostOfLink(url() as string) : ''}
        hint={title() === null && ofPage() ? 'Taken from the page. You can write another.' : null}
        value={title() ?? ofPage()}
        onChange={setTitle}
      />
      <Text role="small" tone="muted">
        It stands over the conversation, for everyone in it.
      </Text>
      <Button
        testTag="save-bookmark"
        kind="primary"
        alignSelf="start"
        loading={busy()}
        enabled={!busy() && !!url()}
        onPress={() => void save()}
      >
        {before ? 'Save' : 'Add bookmark'}
      </Button>
    </Column>
  )
}
