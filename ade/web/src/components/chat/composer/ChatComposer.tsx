import { lazy, Suspense } from 'react'
import type { ComposerChoice } from '@/lib/composer-choice'
import { Composer } from '../Composer'
import { composerCardClass } from '../composer-chrome'
import type { ComposerHost } from './host'
import { lexicalComposerProps } from './lexical-props'

function ClassicComposer({ host }: { host: ComposerHost }) {
  return <Composer {...lexicalComposerProps(host)} />
}

/** The rich composer's place when it could not be loaded, and why it is this one. */
function ClassicInstead({ host }: { host: ComposerHost }) {
  return (
    <>
      <p role="status" className="px-3 pb-1.5 text-xs text-ink-faint">
        The rich text composer could not be loaded. This is the usual one; your
        draft is in it. Reload the page to try again.
      </p>
      <ClassicComposer host={host} />
    </>
  )
}

/**
 * Loaded by those who switched it on only. Without an answer the classic
 * composer takes over and says so; the draft is the same in both.
 */
const RichComposer = lazy(() =>
  import('./tiptap/RichComposer').then(
    ({ RichComposer: Rich }) => ({ default: Rich }),
    (error: unknown) => {
      console.error('[composer] the rich composer did not load', error)
      return { default: ClassicInstead }
    },
  ),
)

/**
 * The composer under a conversation. The chat talks to it through `host`
 * alone, so which composer is behind it is decided here and nowhere else.
 * `choice` comes from the chat, not from a hook here: a switch has to build
 * the host again, or the next composer would open with an old draft.
 */
export function ChatComposer({
  host,
  choice,
}: {
  host: ComposerHost
  choice: ComposerChoice
}) {
  if (choice !== 'rich') return <ClassicComposer host={host} />
  return (
    <Suspense
      fallback={
        <div className="composer-shell" aria-busy="true">
          <div className={`composer-card h-30 ${composerCardClass}`} />
        </div>
      }
    >
      <RichComposer host={host} />
    </Suspense>
  )
}
