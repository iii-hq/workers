/**
 * The console's messages in the corner. From T3 Code
 * (apps/web/src/components/ui/toast.tsx at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's buttons, icons and colours; one stack at the
 * top right; a toast says whether it can be read; an update starts its time
 * again, also when it takes away the button that was just pressed. Left out: toasts tied to a thread and toasts at an element. What is
 * in a toast is in `toast-body.tsx`.
 *
 *   const id = toastManager.add(stackedToast({ type: 'loading', title, timeout: 0 }))
 *   toastManager.update(id, stackedToast({ type: 'success', title }))
 *   toastManager.close(id)
 *
 * `update` leaves one alone that was closed; `add` with the same `id` brings
 * it back.
 */
import { Toast } from '@base-ui/react/toast'
import { X } from '@iii-workers/icons'
import {
  type CSSProperties,
  type RefObject,
  useEffect,
  useEffectEvent,
  useRef,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import { ToastBodyContent, type ToastData } from './toast-body'
import {
  buildVisibleToastLayout,
  shouldHideCollapsedToastContent,
} from './toast-layout'

export { stackedToast } from './toast-helpers'

type ToastManager = ReturnType<typeof Toast.createToastManager<ToastData>>
type ToastManagerListener = Parameters<ToastManager[' subscribe']>[0]
type ToastManagerEvent = Parameters<ToastManagerListener>[0]

/** Base UI's manager drops what is added before a provider listens. */
function createBufferedToastManager(): ToastManager {
  const manager = Toast.createToastManager<ToastData>()
  const listeners = new Set<ToastManagerListener>()
  const pending: ToastManagerEvent[] = []
  manager[' subscribe']((event) => {
    if (listeners.size === 0) {
      pending.push(event)
      return
    }
    for (const listener of listeners) listener(event)
  })
  return {
    ...manager,
    ' subscribe'(listener) {
      listeners.add(listener)
      for (const event of pending.splice(0)) listener(event)
      return () => {
        listeners.delete(listener)
      }
    },
  }
}

export const toastManager = createBufferedToastManager()

const ASK_EVERY_MS = 1_000

function ToastVisibleAutoDismiss({
  toastId,
  dismissAfterVisibleMs,
  staysUnless,
  held,
}: {
  toastId: string
  dismissAfterVisibleMs: number | undefined
  staysUnless: (() => boolean) | undefined
  /** The pointer or the focus is on the messages: its time starts after that. */
  held: boolean
}) {
  const asks = staysUnless !== undefined
  const mayGo = useEffectEvent(() => staysUnless?.() ?? true)
  // It pauses on visibilitychange, focus and blur: only visible time counts.
  useEffect(() => {
    if (held || !dismissAfterVisibleMs || dismissAfterVisibleMs <= 0) return
    let remainingMs = dismissAfterVisibleMs
    let startedAtMs: number | null = null
    let timeoutId: number | undefined

    const pause = () => {
      if (startedAtMs === null) return
      remainingMs = Math.max(0, remainingMs - (Date.now() - startedAtMs))
      startedAtMs = null
      window.clearTimeout(timeoutId)
    }
    const start = () => {
      if (startedAtMs !== null) return
      startedAtMs = Date.now()
      const step = asks ? Math.min(remainingMs, ASK_EVERY_MS) : remainingMs
      timeoutId = window.setTimeout(() => {
        startedAtMs = null
        remainingMs = mayGo() ? remainingMs - step : dismissAfterVisibleMs
        if (remainingMs > 0) start()
        else toastManager.close(toastId)
      }, step)
    }
    const syncTimer = () => {
      if (document.visibilityState === 'visible' && document.hasFocus()) start()
      else pause()
    }

    syncTimer()
    document.addEventListener('visibilitychange', syncTimer)
    window.addEventListener('focus', syncTimer)
    window.addEventListener('blur', syncTimer)
    return () => {
      document.removeEventListener('visibilitychange', syncTimer)
      window.removeEventListener('focus', syncTimer)
      window.removeEventListener('blur', syncTimer)
      pause()
    }
  }, [held, asks, dismissAfterVisibleMs, toastId])

  return null
}

/** There as long as the toast it is in can be read. */
function ToastReadable({ onReadable }: Pick<ToastData, 'onReadable'>) {
  const tell = useEffectEvent((readable: boolean) => onReadable?.(readable))
  useEffect(() => {
    tell(true)
    return () => tell(false)
  }, [])
  return null
}

const consumeToastEscape: NonNullable<Toast.Root.Props['onKeyDown']> = (
  event,
) => {
  if (
    event.key !== 'Escape' ||
    !event.currentTarget.contains(
      event.currentTarget.ownerDocument.activeElement,
    )
  )
    return
  if (
    event.defaultPrevented ||
    event.nativeEvent.isComposing ||
    event.keyCode === 229
  )
    return event.preventBaseUIHandler()
  event.preventDefault()
  event.nativeEvent.stopPropagation()
}

/**
 * An update can take away the button the pointer or the focus is on. The
 * browser reports no leaving of an element that is gone, so Base UI would hold
 * the stack open, and its time, for good. This says it in the browser's place.
 */
function useLeaveOfGoneButtons(
  viewport: RefObject<HTMLElement | null>,
  toasts: readonly unknown[],
) {
  const touched = useRef(false)
  const pointerLeft = useEffectEvent((to: EventTarget | null) => {
    viewport.current?.dispatchEvent(
      new MouseEvent('mouseout', { bubbles: true, relatedTarget: to }),
    )
  })

  // biome-ignore lint/correctness/useExhaustiveDependencies: looks after every change of a toast.
  useEffect(() => {
    if (!viewport.current?.contains(document.activeElement))
      viewport.current?.dispatchEvent(
        new FocusEvent('focusout', { bubbles: true }),
      )
    // A tap counts as a pointer that came, and no finger ever says it left.
    if (touched.current) pointerLeft(document.body)
  }, [viewport, toasts])

  useEffect(() => {
    let inside = false
    const down = ({ pointerType }: PointerEvent) => {
      touched.current = pointerType === 'touch'
    }
    const over = ({ target }: MouseEvent) => {
      const was = inside
      inside = viewport.current?.contains(target as Node) ?? false
      if (was && !inside) pointerLeft(target)
    }
    document.addEventListener('mouseover', over)
    document.addEventListener('pointerdown', down, true)
    return () => {
      document.removeEventListener('mouseover', over)
      document.removeEventListener('pointerdown', down, true)
    }
  }, [viewport])
}

export function ToastProvider({
  children,
  ...props
}: Omit<Toast.Provider.Props, 'toastManager'>) {
  return (
    <Toast.Provider toastManager={toastManager} {...props}>
      {children}
      <Toasts />
    </Toast.Provider>
  )
}

function Toasts() {
  const { toasts } = Toast.useToastManager<ToastData>()
  const layout = buildVisibleToastLayout(toasts)
  const viewport = useRef<HTMLDivElement>(null)
  useLeaveOfGoneButtons(viewport, toasts)
  return (
    <Toast.Portal>
      <Toast.Viewport
        ref={viewport}
        aria-label="Notifications"
        // viewport: phone chrome. Below the console's bar and the pane's: one that
        // waits for the person must not lie on their buttons.
        className="fixed top-[calc(var(--toast-inset)+var(--toast-header-offset))] right-(--toast-inset) z-100 mx-auto flex w-[calc(100%-var(--toast-inset)*2)] max-w-90 font-inter [--toast-header-offset:--spacing(28)] [--toast-inset:--spacing(4)] sm:[--toast-header-offset:--spacing(23)]"
        style={
          {
            '--toast-frontmost-height': `${layout.frontmostHeight}px`,
          } as CSSProperties
        }
      >
        {layout.items.map(({ toast, visibleIndex, offsetY }) => (
          <Toast.Root
            key={toast.id}
            className={cn(
              'absolute top-0 right-0 bottom-auto left-auto z-[calc(9999-var(--toast-index))] w-full origin-top overflow-visible rounded-lg bg-popover text-popover-foreground shadow-floating ring-1 ring-popover-edge select-none [transition:transform_.5s_cubic-bezier(.22,1,.36,1),opacity_.5s,height_.15s] motion-reduce:transition-none',
              'after:absolute after:top-full after:left-0 after:h-[calc(var(--toast-gap)+1px)] after:w-full',
              visibleIndex > 0
                ? 'not-data-expanded:[--toast-calc-height:var(--toast-frontmost-height)] data-expanded:[--toast-calc-height:max(var(--toast-frontmost-height,var(--toast-height)),var(--toast-height))]'
                : '[--toast-calc-height:max(var(--toast-frontmost-height,var(--toast-height)),var(--toast-height))]',
              '[--toast-gap:--spacing(3)] [--toast-peek:--spacing(3)] [--toast-scale:calc(max(0,1-(var(--toast-index)*.1)))] [--toast-shrink:calc(1-var(--toast-scale))]',
              // Base UI measures with height:auto; --toast-height as min-height would prevent shrinking.
              visibleIndex > 0
                ? 'not-data-expanded:h-(--toast-calc-height) data-expanded:h-auto'
                : 'h-auto',
              '[--toast-calc-offset-y:calc(var(--toast-offset-y)+var(--toast-index)*var(--toast-gap)+var(--toast-swipe-movement-y))]',
              'transform-[translateX(var(--toast-swipe-movement-x))_translateY(calc(var(--toast-swipe-movement-y)+(var(--toast-index)*var(--toast-peek))+(var(--toast-shrink)*var(--toast-calc-height))))_scale(var(--toast-scale))]',
              'data-limited:opacity-0',
              'data-expanded:transform-[translateX(var(--toast-swipe-movement-x))_translateY(var(--toast-calc-offset-y))]',
              'data-starting-style:transform-[translateX(calc(100%+var(--toast-inset)))_translateY(var(--toast-calc-offset-y))]',
              'data-ending-style:opacity-0',
              'data-ending-style:not-data-limited:not-data-swipe-direction:transform-[translateX(calc(100%+var(--toast-inset)))_translateY(var(--toast-calc-offset-y))]',
              'data-ending-style:data-[swipe-direction=right]:transform-[translateX(calc(var(--toast-swipe-movement-x)+100%+var(--toast-inset)))_translateY(var(--toast-calc-offset-y))]',
              'data-ending-style:data-[swipe-direction=up]:transform-[translateY(calc(var(--toast-swipe-movement-y)-100%-var(--toast-inset)))]',
            )}
            onKeyDown={
              toast.transitionStatus === 'ending'
                ? undefined
                : consumeToastEscape
            }
            style={
              {
                '--toast-index': visibleIndex,
                '--toast-offset-y': `${offsetY}px`,
              } as CSSProperties
            }
            swipeDirection={['right', 'up']}
            toast={toast}
          >
            <div className="absolute -top-1.5 -right-1.5 z-20">
              <Button
                aria-label="Dismiss notification"
                className="rounded-full bg-popover dark:bg-popover"
                onClick={() => toastManager.close(toast.id)}
                size="icon-xs"
                variant="outline"
              >
                <X aria-hidden />
              </Button>
            </div>
            <Toast.Content
              data-toast-content=""
              render={(props, { expanded, behind }) => (
                <div {...props}>
                  {props.children}
                  {/* An update in place starts its time again. */}
                  <ToastVisibleAutoDismiss
                    key={`dismiss-${toast.updateKey}`}
                    dismissAfterVisibleMs={toast.data?.dismissAfterVisibleMs}
                    staysUnless={toast.data?.staysUnless}
                    held={expanded}
                    toastId={toast.id}
                  />
                  {(expanded || !behind) &&
                  !toast.limited &&
                  toast.transitionStatus !== 'ending' ? (
                    <ToastReadable
                      key={toast.updateKey}
                      onReadable={toast.data?.onReadable}
                    />
                  ) : null}
                </div>
              )}
              className={cn(
                'pointer-events-auto min-h-0 overflow-y-visible text-sm transition-opacity duration-250 [overflow-x:clip] data-expanded:opacity-100',
                shouldHideCollapsedToastContent(
                  visibleIndex,
                  layout.items.length,
                ) &&
                  'not-data-expanded:pointer-events-none not-data-expanded:opacity-0',
              )}
            >
              <ToastBodyContent toast={toast} />
            </Toast.Content>
          </Toast.Root>
        ))}
      </Toast.Viewport>
    </Toast.Portal>
  )
}
