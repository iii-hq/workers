/**
 * The app an MCP server's tool brought, as a still picture under its call.
 *
 * The app is a stranger's page and never runs here: the browser worker draws
 * it on the server, and this shows the image. The border and every word
 * around it are the console's own. The server's name is the one it has in this
 * installation's settings, and nothing the app calls itself is repeated.
 * Below it stands the call's plain result, so nobody needs the picture to
 * read the answer.
 */

import { Loader2 } from '@iii-workers/icons'
import { type CSSProperties, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  observeFirstIntersection,
  useLazyAttachment,
} from '@/hooks/use-lazy-attachment'
import { useTheme } from '@/hooks/use-theme'
import {
  type AppPicture as App,
  answerForServer,
  hideServer,
  isAnotherServer,
  type NoPictureReason,
  requestAppPicture,
  useAppPicture,
  useAppPictures,
  useIsAppTool,
  useTakesBack,
} from '@/lib/app-pictures'
import type { FunctionCallMessage } from '@/types/chat'

/** Why there is no picture. `again`: trying again can help. */
const REASONS: Record<
  NoPictureReason,
  { words: (server: string, addresses: string) => string; again?: true }
> = {
  needs_internet: {
    words: (server, addresses) =>
      `The app from ${server} needs something from the internet (${addresses}), so there is no picture`,
  },
  unread: {
    words: (server) => `No picture: the app from ${server} couldn't be read`,
    again: true,
  },
  no_answer: {
    words: () => "No picture: iii didn't say whether it can draw apps",
    again: true,
  },
  no_browser: {
    words: () => 'No picture: the browser worker that draws apps is missing',
    again: true,
  },
  no_chromium: {
    words: () => "No picture: the browser worker's Chromium isn't installed",
    again: true,
  },
  no_sandbox: {
    words: () =>
      'No picture: an app is only drawn in a sandboxed Chromium, and this machine has none',
    again: true,
  },
  too_big: { words: () => 'No picture: the app is too big' },
  too_slow: {
    words: () => 'No picture: the app took too long',
    again: true,
  },
  too_many: {
    words: () => 'No picture: this chat had 20 in the last hour',
    again: true,
  },
  left_its_page: { words: () => 'No picture: the app left its page' },
  empty: { words: () => 'No picture: the app showed nothing', again: true },
  withheld: {
    words: () =>
      "No picture: a hook changed this call or didn't clear it, and the app can't draw from what is left",
  },
  server_changed: {
    words: (server) => `The server behind ${server} has changed`,
  },
  failed: { words: () => 'No picture: the app crashed', again: true },
}

/** The text of a call's result, as the model got it. */
export function resultText(output: unknown): string {
  const content = (output as { content?: unknown } | null | undefined)?.content
  const blocks = Array.isArray(output) ? output : content
  if (typeof output === 'string') return output
  if (!Array.isArray(blocks)) return ''
  return blocks
    .filter((block) => block?.type === 'text' && typeof block.text === 'string')
    .map((block) => block.text)
    .join('\n')
    .trim()
}

/** `text`: show the result below the picture, unless the open row does. */
export function AppPicture({
  message,
  text,
}: {
  message: FunctionCallMessage
  text: boolean
}) {
  const { sessionId, resultEntryId: entryId, functionId } = message
  const [theme] = useTheme()
  const on = useAppPictures()
  const state = useAppPicture(sessionId, entryId)
  const place = useRef<HTMLDivElement>(null)
  const dark = theme === 'dark'
  const ask = (again: boolean) => {
    if (sessionId && entryId)
      void requestAppPicture({ sessionId, entryId, functionId, dark, again })
  }
  const wanted = on && !!sessionId && !!entryId
  // A server can connect while its call is in sight.
  const isAppTool = useIsAppTool(functionId)
  // The theme of the moment it comes into view: a picture keeps its own.
  // biome-ignore lint/correctness/useExhaustiveDependencies: asked once per call
  useEffect(() => {
    if (!wanted || !place.current) return
    return observeFirstIntersection(place.current, () => ask(false))
  }, [wanted, sessionId, entryId, isAppTool])

  if (!wanted) return null
  return (
    <div ref={place} data-app-picture={state.phase}>
      {state.phase === 'drawing' ? (
        <p
          role="status"
          className="flex items-center gap-2 px-3 py-2 text-meta text-ink-faint"
        >
          <Loader2 aria-hidden className="size-4 animate-spin" />
          Drawing the app
        </p>
      ) : state.phase === 'offered' ? (
        <p className="m-0 px-3 py-1 text-meta">
          <Button variant="link" size="sm" onClick={() => ask(true)}>
            Draw the picture
          </Button>
        </p>
      ) : state.phase === 'failed' ? (
        <NoPicture
          words="The picture couldn't be drawn"
          onAgain={() => ask(true)}
        />
      ) : state.phase === 'done' ? (
        <>
          {state.app.picture ? (
            <Framed app={state.app} sessionId={sessionId} />
          ) : state.app.changed ? (
            <Changed app={state.app} onAgain={() => ask(true)} />
          ) : (
            <Without app={state.app} onAgain={() => ask(true)} />
          )}
          {text && state.app.picture && !message.unloaded ? (
            <p
              data-app-result-text=""
              className="mt-2 line-clamp-6 whitespace-pre-wrap break-words px-3 text-meta text-ink"
            >
              {resultText(message.output) || 'This tool gave no text'}
            </p>
          ) : null}
        </>
      ) : null}
    </div>
  )
}

function Framed({ app, sessionId }: { app: App; sessionId: string }) {
  const picture = app.picture
  const stored = useLazyAttachment(sessionId, picture?.attachment_id, true)
  if (!picture) return null
  const label = `Picture of an app from ${app.server}`
  const size = {
    '--app-width': `${picture.width}px`,
    '--app-shape': `${picture.width} / ${picture.height}`,
  } as CSSProperties
  const notes = [
    picture.cut && 'The picture ends here, the app goes on',
    picture.reduced && "Drawn without data a hook changed or didn't clear",
    picture.unasked &&
      "The app didn't ask for this call, so it may show nothing of it",
    app.left_out?.length && `Left out: ${app.left_out.join(', ')}`,
  ].filter(Boolean)
  return (
    <figure
      ref={stored.ref}
      className="mx-0 mt-2 mb-0 max-w-full w-(--app-width) overflow-hidden rounded-lg border-2 border-edge bg-surface"
      style={size}
    >
      <figcaption className="flex flex-wrap items-center justify-between gap-x-3 border-b border-edge px-3 py-1.5 text-meta text-ink">
        <span>{label}</span>
        <HideApps app={app} />
      </figcaption>
      {stored.state.phase === 'ready' ? (
        <img
          src={stored.state.dataUrl}
          alt={`${label}. The result is below as text.`}
          width={picture.width}
          height={picture.height}
          data-image-zoom=""
          // biome-ignore lint/a11y/noNoninteractiveTabindex: MessageList opens the focused picture in the viewer with Enter or Space
          tabIndex={0}
          className="block h-auto w-full cursor-zoom-in focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
        />
      ) : (
        <div className="flex aspect-(--app-shape) w-full items-center justify-center text-meta text-ink-faint">
          {stored.state.phase === 'failed' ? (
            stored.state.retryable ? (
              <Button variant="secondary" size="sm" onClick={stored.request}>
                Load the picture again
              </Button>
            ) : (
              "Can't load the picture"
            )
          ) : (
            <Loader2 aria-hidden className="size-4 animate-spin" />
          )}
        </div>
      )}
      {notes.length > 0 ? (
        <div className="border-t border-edge px-3 py-1.5 text-meta break-words text-ink-faint">
          {notes.map((note) => (
            <p key={String(note)} className="m-0">
              {note}
            </p>
          ))}
        </div>
      ) : null}
    </figure>
  )
}

function Without({ app, onAgain }: { app: App; onAgain: () => void }) {
  const { words, again } = REASONS[app.reason ?? 'failed'] ?? REASONS.failed
  return (
    <NoPicture
      words={words(app.server, (app.left_out ?? []).join(', '))}
      onAgain={again && onAgain}
    />
  )
}

function NoPicture({
  words,
  onAgain,
}: {
  words: string
  onAgain?: () => void
}) {
  return (
    <p className="m-0 flex flex-wrap items-center gap-x-2 px-3 py-1 text-meta break-words text-ink-faint">
      <span>{words}</span>
      {onAgain ? (
        <Button variant="link" size="sm" onClick={onAgain}>
          Try again
        </Button>
      ) : null}
    </p>
  )
}

/** Another server stands behind a name the person knows. Nothing of its app shows before the answer. */
function Changed({ app, onAgain }: { app: App; onAgain: () => void }) {
  const [state, setState] = useState<'asks' | 'saves' | 'failed'>('asks')
  const { read = false } = app.changed ?? {}
  const addresses = (app.left_out ?? []).join(', ')
  const answer = (show: boolean) => {
    setState('saves')
    answerForServer(app, show ? 'show' : 'dont_show').then(
      () => show && onAgain(),
      // Yet another server stands there by now, so it asks about that one.
      (why) => (isAnotherServer(why) ? onAgain() : setState('failed')),
    )
  }
  return (
    <div className="flex flex-wrap items-center gap-x-2 px-3 py-1 text-meta text-ink">
      <span className="break-words">
        {REASONS.server_changed.words(app.server, '')}.{' '}
        {!read
          ? "The addresses its app loads from couldn't be read."
          : addresses
            ? `Its app needs something from the internet (${addresses}), which can't be allowed yet.`
            : 'Its app asks for nothing from the internet.'}
      </span>
      {read ? (
        <Button
          variant="link"
          size="sm"
          disabled={state === 'saves'}
          onClick={() => answer(true)}
        >
          Show
        </Button>
      ) : (
        <Button variant="link" size="sm" onClick={onAgain}>
          Try again
        </Button>
      )}
      <Button
        variant="link"
        size="sm"
        disabled={state === 'saves'}
        onClick={() => answer(false)}
      >
        Don't show
      </Button>
      {state === 'failed' ? (
        <span role="alert" className="text-warn">
          That wasn't saved. Try again.
        </span>
      ) : null}
    </div>
  )
}

/** "Don't show" from the picture: it stays, and the server's next ones don't come. */
function HideApps({ app }: { app: App }) {
  // All pictures of a server stand the same.
  const takeBack = useTakesBack(app)
  const [state, setState] = useState<'idle' | 'saves' | 'failed'>('idle')
  const hidden = takeBack !== undefined
  const change = () => {
    setState('saves')
    const saved = takeBack ? takeBack() : hideServer(app)
    saved.then(
      () => setState('idle'),
      () => setState('failed'),
    )
  }
  return (
    <span className="flex items-center gap-x-2 text-ink-faint">
      <span role="status">
        {state === 'failed'
          ? "That wasn't saved."
          : hidden
            ? "Its next apps won't show."
            : ''}
      </span>
      <Button
        variant="link"
        size="sm"
        disabled={state === 'saves'}
        aria-label={
          hidden
            ? `Show apps from ${app.server} again`
            : `Don't show apps from ${app.server}`
        }
        onClick={change}
      >
        {hidden ? 'Undo' : "Don't show"}
      </Button>
    </span>
  )
}
