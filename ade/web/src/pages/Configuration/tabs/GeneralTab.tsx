import { type ComponentProps, lazy, Suspense } from 'react'
import { Skeleton } from '@/components/ui/Skeleton'
import { GENERAL_LOADING } from '../lib/reveal-general-row'
import type { ConsoleSettingsTab } from './ConsoleSettingsTab'
import { EditorEmptyState } from './WorkersTab/EmptyState'

type Props = ComponentProps<typeof ConsoleSettingsTab>

function NotLoaded(_: Props) {
  return (
    <div role="alert">
      <EditorEmptyState
        // eslint-disable-next-line console/no-untranslated-copy -- the translations come with what couldn't be loaded
        title="Could not load the General settings"
        // eslint-disable-next-line console/no-untranslated-copy -- see above
        description="Reload the page to try again."
      />
    </div>
  )
}

/**
 * The library for other languages, and the file of the chosen one, load with
 * the only page that is translated so far: the console starts without them.
 * The page waits for both, so it never shows in the wrong language first.
 */
const Loaded = lazy(async () => {
  try {
    const { startLanguage, TranslatedGeneralTab } = await import(
      './TranslatedGeneralTab'
    )
    await startLanguage()
    return { default: TranslatedGeneralTab }
  } catch (error) {
    console.warn('[settings] could not load the General settings', error)
    return { default: NotLoaded }
  }
})

export function GeneralTab(props: Props) {
  return (
    <Suspense
      fallback={
        <div
          role="status"
          id={GENERAL_LOADING}
          // eslint-disable-next-line console/no-untranslated-copy -- said before the translations are here
          aria-label="Loading the General settings"
          className="flex w-full max-w-190 flex-col gap-4 px-5 pt-6 @3xl:px-14"
        >
          <Skeleton className="h-5 w-40" />
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-9 w-full" />
        </div>
      }
    >
      <Loaded {...props} />
    </Suspense>
  )
}
