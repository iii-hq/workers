/** Gives the team an emoji: a small picture under a name. */

import { Button, Input } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { useEffect, useRef, useState } from 'react'
import { useTeamEmoji } from './custom'
import { emojiName } from './emoji'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { say } from './say'
import { useScreen } from './screen'
import { toBase64 } from './transfer'

const MOST = 256 * 1024
/** As large as it is ever drawn, on a screen with three points for each. */
const SIDE = 128
const KINDS = 'image/png,image/gif,image/jpeg,image/webp'

interface Picture {
  name: string
  blob: Blob
  url: string
}

/** The picture small enough to go to everyone. One that moves is taken as it is: drawn again it would stand still. */
async function small(file: File): Promise<Blob> {
  if (!KINDS.split(',').includes(file.type)) throw new Error('Choose a PNG, GIF, JPEG or WebP.')
  if (file.type === 'image/gif') {
    if (file.size > MOST) throw new Error(`This GIF has ${formatBytes(file.size)}. Up to 256 KB fit.`)
    return file
  }
  const picture = await createImageBitmap(file).catch(() => {
    throw new Error('This picture could not be read.')
  })
  const scale = Math.min(1, SIDE / Math.max(picture.width, picture.height))
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(picture.width * scale))
  canvas.height = Math.max(1, Math.round(picture.height * scale))
  const drawing = canvas.getContext('2d')
  if (!drawing) throw new Error('This browser cannot make the picture smaller.')
  drawing.imageSmoothingQuality = 'high'
  drawing.drawImage(picture, 0, 0, canvas.width, canvas.height)
  picture.close()
  const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/png'))
  if (!blob) throw new Error('This picture could not be read.')
  return blob
}

export function AddEmoji({ onClose }: { onClose: () => void }) {
  const { model } = useScreen()
  const team = useTeamEmoji()
  const [picture, setPicture] = useState<Picture | null>(null)
  const [refused, setRefused] = useState<string | null>(null)
  const [typed, setTyped] = useState<string | null>(null)
  const chooser = useRef<HTMLInputElement>(null)
  const { busy, error, submit } = useSubmit(onClose)
  const name = typed ?? (picture ? emojiName(picture.name) : '')
  const wrong =
    name && !/^[a-z0-9_-]{1,32}$/.test(name)
      ? name.length > 32
        ? 'A name has up to 32 letters.'
        : 'Only small letters, numbers, _ and -.'
      : team.some((e) => e.name === name)
        ? `There is an emoji :${name}: already.`
        : null

  const take = async (files: ArrayLike<File> | null | undefined) => {
    const file = files?.[0]
    if (!file) return
    setRefused(null)
    try {
      const blob = await small(file)
      setPicture({ name: file.name, blob, url: URL.createObjectURL(blob) })
    } catch (e) {
      setRefused(say(e))
    }
  }
  useEffect(() => () => void (picture && URL.revokeObjectURL(picture.url)), [picture])

  // A picture from the clipboard, wherever the caret is.
  const paste = useRef(take)
  paste.current = take
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      if (!e.clipboardData?.files.length) return
      e.preventDefault()
      void paste.current(e.clipboardData.files)
    }
    document.addEventListener('paste', onPaste)
    return () => document.removeEventListener('paste', onPaste)
  }, [])

  return (
    <FormDialog
      about="Everyone on the team can use it. You can take it away again, and so can an admin."
      onClose={onClose}
      onSubmit={submit(async () => {
        if (!picture) return
        const bytes = new Uint8Array(await picture.blob.arrayBuffer())
        await model.call('emoji::add', { name, picture: toBase64(bytes) })
      })}
      title="Add emoji"
    >
      {/* biome-ignore lint/a11y/noStaticElementInteractions: the button in it does the same */}
      <div
        className="tc-field"
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault()
          void take(e.dataTransfer.files)
        }}
      >
        <span className="tc-field__label">Picture</span>
        <div className="tc-upload-emoji">
          <span className="tc-upload-emoji__see">
            {picture ? <img alt="" height={32} src={picture.url} width={32} /> : null}
          </span>
          <span className="tc-file__about">
            <span className="tc-file__name">{picture?.name ?? 'No picture yet'}</span>
            {picture ? <span className="tc-file__size">{formatBytes(picture.blob.size)}</span> : null}
          </span>
          <input
            accept={KINDS}
            hidden
            onChange={(e) => {
              void take([...(e.target.files ?? [])])
              e.target.value = ''
            }}
            ref={chooser}
            type="file"
          />
          <Button onClick={() => chooser.current?.click()} size="sm" type="button" variant="secondary">
            {picture ? 'Choose another' : 'Choose a picture'}
          </Button>
        </div>
        {refused ? (
          <p className="tc-field__wrong" role="alert">
            {refused}
          </p>
        ) : (
          <p>PNG, GIF, JPEG or WebP, up to 256 KB. A square one looks best.</p>
        )}
      </div>
      <Field
        hint={
          wrong ? (
            <span className="tc-field__wrong" role="alert">
              {wrong}
            </span>
          ) : (
            <>
              People write <strong>:{name || 'ship_day'}:</strong>. Small letters, numbers, _ and -.
            </>
          )
        }
        label="Name"
      >
        {(id) => (
          <Input
            autoComplete="off"
            id={id}
            maxLength={40}
            onChange={(value: string) =>
              setTyped(value.toLowerCase().replace(/[:\s]+/g, (all) => (all.includes(':') ? '' : '_')))
            }
            spellCheck={false}
            value={name}
          />
        )}
      </Field>
      <Foot
        busy={busy}
        busyLabel="Adding…"
        disabled={!picture || !name || wrong !== null}
        error={error}
        label="Add emoji"
        onCancel={onClose}
      />
    </FormDialog>
  )
}
