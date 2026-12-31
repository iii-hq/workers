import { Undo2 } from '@iii-workers/icons'
import { Fragment, useEffect, useId, useRef, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { KeyHint } from '@/components/ui/KeyHint'
import { Pressable } from '@/components/ui/Pressable'
import type { Platform } from '@/lib/keybindings/bindings'
import {
  bindingFromEvent,
  type TakenKeys,
  whyNotKeys,
} from '@/lib/keybindings/record'

interface ShortcutKeysProps {
  id: string
  title: string
  bindings: readonly string[]
  platform: Platform
  digitIndex?: boolean
  /** They are the person's own: the default can be put back. */
  own?: boolean
  /** What the settings have for it that is no key. */
  unread?: readonly string[]
  /** What the open pages offer, and by which keys. */
  pages?: readonly TakenKeys[]
  /** `null`: the default. Without it the keys are only shown. */
  onChange?: (id: string, keys: readonly string[] | null) => void
}

/** What can't be read in the settings, and how it has to be written. */
export const unreadText = (unread: readonly string[]) =>
  `The settings have ${unread.map((one) => `“${one}”`).join(', ')}, which can’t be read. Write keys as Alt+J or Mod+Shift+J.`

/** The keys of one action. Press them to record others. */
export function ShortcutKeys({
  id,
  title,
  bindings,
  platform,
  digitIndex,
  own = false,
  unread = [],
  pages,
  onChange,
}: ShortcutKeysProps) {
  const [recording, setRecording] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const button = useRef<HTMLButtonElement>(null)
  const hint = useId()
  useEffect(() => {
    if (recording) button.current?.focus()
  }, [recording])
  const stop = () => {
    setRecording(false)
    setProblem(null)
  }
  const save = (keys: readonly string[] | null) => {
    onChange?.(id, keys)
    stop()
  }

  // Alternatives, not one chord: without a separator `tab` and `shift tab`
  // read as a single four-key press.
  const keys =
    bindings.length > 0 ? (
      bindings.map((binding, index) => (
        <Fragment key={binding}>
          {index > 0 ? (
            <span className="text-meta text-muted-foreground">or</span>
          ) : null}
          <KeyHint
            binding={binding}
            platform={platform}
            digitRange={digitIndex}
            tone="sheet"
          />
        </Fragment>
      ))
    ) : (
      <span className="text-xs text-muted-foreground">None</span>
    )
  const notRead =
    unread.length > 0 ? (
      <span className="basis-full pb-1 text-right text-xs text-alert">
        {unreadText(unread)}
      </span>
    ) : null
  if (!onChange)
    return (
      <>
        <span className="flex shrink-0 items-center gap-1.5">{keys}</span>
        {notRead}
      </>
    )

  return (
    <>
      <span className="flex shrink-0 items-center gap-0.5">
        {own && !recording ? (
          <IconButton
            size="sm"
            label={`Put the default keys back: ${title}`}
            tooltip="Default"
            onClick={() => save(null)}
          >
            <Undo2 aria-hidden />
          </IconButton>
        ) : null}
        <Pressable
          ref={button}
          aria-label={`Change the keys: ${title}`}
          aria-describedby={recording ? hint : undefined}
          data-recording={recording ? '' : undefined}
          className="flex min-h-7 items-center gap-1.5 rounded-md px-1.5 hover:bg-surface-hover data-recording:ring-1 data-recording:ring-ring"
          onClick={() => setRecording(true)}
          onBlur={stop}
          onKeyDown={(event) => {
            if (!recording) return
            // Tab leaves, as from any other control.
            if (event.key === 'Tab' && !event.ctrlKey && !event.altKey) return
            event.preventDefault()
            // Neither the ADE's own keys nor the dialog hear of it.
            event.stopPropagation()
            const bare =
              !event.ctrlKey &&
              !event.altKey &&
              !event.metaKey &&
              !event.shiftKey
            if (bare && event.key === 'Escape') return stop()
            if (bare && ['Backspace', 'Delete'].includes(event.key))
              return save([])
            const pressed = bindingFromEvent(event.nativeEvent, platform)
            if (!pressed) return
            const why = whyNotKeys(id, pressed, platform, pages)
            if (why) return setProblem(`Not possible: ${why}.`)
            save([digitIndex ? pressed.replace(/[1-9]$/, '1') : pressed])
          }}
          // Space and Enter are keys to record, not a click.
          onKeyUp={(event) => {
            if (recording) event.preventDefault()
          }}
        >
          {recording ? (
            <span className="text-xs text-muted-foreground">
              Press the keys…
            </span>
          ) : (
            keys
          )}
        </Pressable>
      </span>
      {recording ? (
        // A line of its own, so that the row keeps its name.
        <span
          id={hint}
          role="status"
          className={
            problem
              ? 'basis-full pb-1 text-right text-xs text-alert'
              : 'basis-full pb-1 text-right text-xs text-muted-foreground'
          }
        >
          {problem ?? 'Esc cancels, backspace takes them away'}
        </span>
      ) : (
        notRead
      )}
    </>
  )
}
