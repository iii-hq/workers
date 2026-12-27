import {
  type RefObject,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from 'react'

// Adapted from T3 Code (MIT), Copyright (c) 2026 T3 Tools Inc.
// apps/web/src/components/ui/open-popups.tsx

type CloseWatcherLike = { onclose: (() => void) | null; destroy: () => void }

/**
 * Runs `onBack` instead of a history step on Android's next Back, until the
 * returned cleanup. The browser spends a watcher on one Back. A layer that
 * refuses to close (busy, unsaved changes) gets a new one with the next touch:
 * two Backs in a row still leave, so it cannot trap anyone. Android only: on a
 * computer the browser sends Escape here too, which every layer already
 * handles itself.
 */
function watchBack(onBack: () => void): () => void {
  const { CloseWatcher } = window as Window & {
    CloseWatcher?: new () => CloseWatcherLike
  }
  if (!CloseWatcher || !/android/i.test(navigator.userAgent)) return () => {}
  let watcher: CloseWatcherLike
  const watch = () => {
    watcher = new CloseWatcher()
    watcher.onclose = () => {
      window.addEventListener('pointerup', watch, { capture: true, once: true })
      onBack()
    }
  }
  watch()
  return () => {
    window.removeEventListener('pointerup', watch, { capture: true })
    watcher.destroy()
  }
}

/**
 * While `open`, Android's Back runs `close` instead of leaving the page. A
 * layer with several pages names the one it shows, so each takes a Back.
 */
export function useCloseOnBack(
  open: boolean,
  close: () => void,
  page?: string,
): void {
  const onBack = useEffectEvent(close)
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new page takes a Back of its own
  useEffect(() => (open ? watchBack(onBack) : undefined), [open, page])
}

interface LayerRootProps<Details, Actions> {
  open?: boolean
  defaultOpen?: boolean
  onOpenChange?: (open: boolean, details: Details) => void
  actionsRef?: RefObject<Actions | null>
}

/**
 * `useCloseOnBack` for a Base UI root (dialog, menu, popover, select): spread
 * the result after the caller's props. Back closes it the way its own close
 * button does, through `onOpenChange`, so a caller can still refuse. `enabled`
 * is off for a layer that is a page of its own in the browser's history.
 */
export function useLayerCloseOnBack<
  Details extends { readonly isCanceled: boolean },
  Actions extends { close: () => void },
>(
  {
    open,
    defaultOpen = false,
    onOpenChange,
    actionsRef,
  }: LayerRootProps<Details, Actions>,
  enabled = true,
) {
  const ownActionsRef = useRef<Actions | null>(null)
  const ref = actionsRef ?? ownActionsRef
  const [uncontrolledOpen, setUncontrolledOpen] = useState(defaultOpen)
  useCloseOnBack(enabled && (open ?? uncontrolledOpen), () =>
    ref.current?.close(),
  )
  return {
    actionsRef: ref,
    onOpenChange: (next: boolean, details: Details) => {
      onOpenChange?.(next, details)
      if (!details.isCanceled) setUncontrolledOpen(next)
    },
  }
}
