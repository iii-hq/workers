import { lazy, Suspense } from 'react'
import type { ComposerChoice } from '@/lib/composer-choice'
import { Composer } from '../Composer'
import { composerCardClass } from '../composer-chrome'
import type { ComposerHost } from './host'
import { lexicalComposerProps } from './lexical-props'

function ClassicComposer({ host }: { host: ComposerHost }) {
  return <Composer {...lexicalComposerProps(host)} />
}

/**
 * Loaded by those who switched it on only. Without an answer the classic
 * composer takes over; the draft is the same in both.
 */
const RichComposer = lazy(() =>
  import('./tiptap/RichComposer').then(
    ({ RichComposer: Rich }) => ({ default: Rich }),
    () => ({ default: ClassicComposer }),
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
