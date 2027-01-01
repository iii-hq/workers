import { type ChangeEvent, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Slider } from '@/components/shadcn/slider'
import { useAppearance, writeAppearance } from '@/lib/appearance-prefs'
import {
  forgetPicture,
  keepPicture,
  PICTURE_TYPES,
  readPicture,
} from '@/lib/chat-picture/picture-file'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** The picture behind the chat: a file of the person's own, on this device. */
export function ChatPictureRow() {
  const [{ chatPicture, chatPictureStrength }] = useAppearance()
  const input = useRef<HTMLInputElement>(null)
  const choose = useRef<HTMLButtonElement>(null)
  const [busy, setBusy] = useState(false)
  const [said, setSaid] = useState('')

  const take = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0]
    // The same file again is a choice too.
    event.target.value = ''
    if (!file) return
    setBusy(true)
    setSaid('')
    const picture = await readPicture(file)
    if (typeof picture === 'string') {
      setSaid(picture)
    } else {
      try {
        await keepPicture(picture)
        writeAppearance({ chatPicture: picture.id })
        setSaid('The picture is behind the messages now.')
      } catch {
        setSaid('This browser has no room to keep it.')
      }
    }
    setBusy(false)
  }

  const remove = async () => {
    writeAppearance({ chatPicture: null })
    // The button it was removed with goes away.
    choose.current?.focus()
    try {
      await forgetPicture()
      setSaid('The picture is gone.')
    } catch {
      setSaid(
        'It no longer shows, but this browser could not delete the file. Clearing its site data does.',
      )
    }
  }

  return (
    <SettingsRow
      id={GENERAL_ANCHOR.chatPicture}
      layout="stacked"
      label="Background picture"
      description="One of your own, behind the messages. It stays in this browser and shows as far as text can be read."
      control={
        <div className="flex w-full min-w-0 flex-col items-start gap-3">
          <div className="flex flex-wrap gap-2">
            <Button
              ref={choose}
              type="button"
              variant="outline"
              disabled={busy}
              focusableWhenDisabled
              onClick={() => input.current?.click()}
            >
              {chatPicture ? 'Choose another' : 'Choose a picture'}
            </Button>
            {chatPicture ? (
              <Button
                type="button"
                variant="ghost"
                onClick={() => void remove()}
              >
                Remove
              </Button>
            ) : null}
          </div>
          <input
            ref={input}
            type="file"
            accept={PICTURE_TYPES.join(',')}
            hidden
            aria-label="Picture file"
            onChange={(event) => void take(event)}
          />
          {chatPicture ? (
            <div className="flex w-full max-w-80 items-center gap-2">
              <Slider
                aria-label="How much of the picture shows"
                value={[chatPictureStrength]}
                min={0}
                max={100}
                step={5}
                largeStep={20}
                getAriaValueText={(_, value) => `${value} %`}
                onValueChange={(next) =>
                  writeAppearance({
                    chatPictureStrength: Array.isArray(next) ? next[0] : next,
                  })
                }
              />
              <output className="w-14 shrink-0 text-right text-sm tabular-nums text-muted-foreground">
                {chatPictureStrength} %
              </output>
            </div>
          ) : null}
          {/* Always there: a screen reader only hears a place it knows. */}
          <div aria-live="polite" className="text-sm text-muted-foreground">
            {said}
          </div>
        </div>
      }
    />
  )
}
