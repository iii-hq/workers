// @vitest-environment jsdom
import type { Drawing, DrawOnPictureProps } from '@iii-workers/draw'
import { type LexicalEditor, REDO_COMMAND, UNDO_COMMAND } from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'

/** Drawing on a picture of the draft, up to what the message then holds. */

const draw = vi.hoisted(() => ({
  paint: vi.fn(),
  shown: null as DrawOnPictureProps | null,
}))
vi.mock('@iii-workers/draw/styles.css', () => ({}))
vi.mock('@iii-workers/draw', () => ({
  paint: draw.paint,
  DrawOnPicture: (props: DrawOnPictureProps) => {
    draw.shown = props
    return null
  },
}))

const marks = { version: 1, width: 1, height: 1, marks: [] } as Drawing
const picture = (id: string, name: string): Attachment => ({
  id,
  name,
  size: 1,
  type: 'image/png',
  file: new File([name], name, { type: 'image/png' }),
  attachmentId: `a_${id}`,
})
/** New ones for every test: marks are kept by the file they are on. */
let shot: Attachment
let other: Attachment

type ComposerProps = ComponentProps<typeof Composer>

let root: Root
let touch = false
const onAttachmentsChange = vi.fn()
const onSubmit = vi.fn()

beforeEach(async () => {
  shot = picture('shot', 'image.png')
  other = picture('other', 'other.png')
  touch = false
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL() {
        return 'blob:picture'
      }
      static revokeObjectURL() {}
    },
  )
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: touch && media.includes('coarse'),
    media,
    addEventListener() {},
    removeEventListener() {},
  }))
  for (const spy of [onAttachmentsChange, onSubmit]) spy.mockReset()
  draw.shown = null
  draw.paint
    .mockReset()
    .mockResolvedValue(new Blob(['painted'], { type: 'image/png' }))
  await mount()
})

const mount = async (held?: Partial<ComposerProps>) => {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render(held)
}
const render = (held?: Partial<ComposerProps>) =>
  act(async () => {
    root.render(
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        onAttachmentsChange={onAttachmentsChange}
        initialAttachments={[shot, other]}
        {...held}
      />,
    )
    await later()
  })

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const later = () => new Promise((resolve) => setTimeout(resolve, 30))
const open = async (name = 'image.png') => {
  await act(async () => {
    document.querySelector<HTMLElement>(`[aria-label="View ${name}"]`)?.click()
  })
  await act(async () => {
    document.querySelector<HTMLElement>('[aria-label="Draw on image"]')?.click()
  })
  // The dialog is a part of its own, loaded with the first click.
  await vi.waitFor(async () => {
    await act(later)
    expect(draw.shown).not.toBeNull()
  }, 4_000)
  return draw.shown as DrawOnPictureProps
}
/** Until the dialog is gone: painting takes its time on a slow machine. */
const gone = () =>
  vi.waitFor(async () => {
    await act(later)
    expect(document.querySelector('[role="dialog"]')).toBeNull()
  }, 4_000)
const press = (props: DrawOnPictureProps) =>
  act(async () => {
    props.onClose()
    await later()
  })
const close = async (props: DrawOnPictureProps) => {
  await press(props)
  await gone()
}
const list = () => onAttachmentsChange.mock.lastCall?.[0] as Attachment[]
const names = () =>
  [...document.querySelectorAll('[data-attachment-node]')].map(
    (chip) => chip.textContent,
  )

it('draws on the draft picture selected with the arrows', async () => {
  await act(async () =>
    document
      .querySelector<HTMLElement>('[aria-label="View image.png"]')
      ?.click(),
  )
  await act(async () =>
    document.querySelector<HTMLElement>('[aria-label="Next picture"]')?.click(),
  )
  await act(async () =>
    document
      .querySelector<HTMLElement>('[aria-label="Draw on image"]')
      ?.click(),
  )
  await vi.waitFor(async () => {
    await act(later)
    expect(draw.shown?.picture).toBe(other.file)
  }, 4_000)
})

it('puts the painted picture in the place of the one drawn on', async () => {
  const props = await open()
  expect(props).toMatchObject({ picture: shot.file, notes: false })
  props.onChange(marks)
  await close(props)
  expect(document.querySelector('[role="dialog"]')).toBeNull()
  expect(onAttachmentsChange).toHaveBeenLastCalledWith(expect.anything(), {
    reason: 'replace',
  })
  const [painted, kept] = list()
  expect(kept.file).toBe(other.file)
  expect(kept.attachmentId).toBe('a_other')
  expect(painted.id).not.toBe('shot')
  // It is stored as a new file: the old copy has no marks.
  expect(painted.attachmentId).toBeUndefined()
  expect(await painted.file?.text()).toBe('painted')
  expect(names()).toHaveLength(2)
  expect(
    document.querySelectorAll(`[data-attachment-node="${painted.id}"]`),
  ).toHaveLength(1)

  // Opened again it is the original with its marks, and without them again
  // the original.
  draw.shown = null
  const again = await open()
  expect(again).toMatchObject({ picture: shot.file, drawing: marks })
  again.onChange(null)
  await close(again)
  expect(list()[0].file).toBe(shot.file)
})

it('changes nothing when nothing was drawn', async () => {
  await close(await open())
  expect(document.querySelector('[role="dialog"]')).toBeNull()
  expect(onAttachmentsChange).not.toHaveBeenCalled()
})

it('keeps the picture and says so when it can’t be painted', async () => {
  draw.paint.mockRejectedValue(new Error('too large'))
  const props = await open()
  props.onChange(marks)
  await close(props)
  expect(onAttachmentsChange).not.toHaveBeenCalled()
  expect(document.querySelector('[data-attach-notice]')?.textContent).toContain(
    'could not be put on image.png',
  )
  // The marks are there when the picture is opened again, and only then.
  await act(async () => root.unmount())
  draw.shown = null
  await mount()
  expect(draw.shown).toBeNull()
  expect(await open()).toMatchObject({ picture: shot.file, drawing: marks })
})

// Prevents: the only stored copy deleted before the other one is back.
it('tells an undo as one change', async () => {
  const props = await open()
  props.onChange(marks)
  await close(props)
  const painted = list()[0]
  onAttachmentsChange.mockClear()
  const editor = (
    document.querySelector('[contenteditable=true]') as unknown as {
      __lexicalEditor: LexicalEditor
    }
  ).__lexicalEditor
  await act(async () => {
    editor.dispatchCommand(UNDO_COMMAND, undefined)
    await later()
  })
  expect(onAttachmentsChange).toHaveBeenCalledExactlyOnceWith(
    expect.anything(),
    { reason: 'replace' },
  )
  expect(list().map((a) => a.id)).toEqual(['other', 'shot'])
  expect(list()[1].attachmentId).toBeUndefined()

  await act(async () => {
    editor.dispatchCommand(REDO_COMMAND, undefined)
    await later()
  })
  expect(list().map((a) => a.id)).toEqual(['other', painted.id])
})

// Prevents: a message that goes out with the picture without its marks.
it('stays open until the marks are on the picture', async () => {
  let painted = (_: Blob) => {}
  draw.paint.mockReturnValue(
    new Promise<Blob>((resolve) => {
      painted = resolve
    }),
  )
  const props = await open()
  props.onChange(marks)
  await press(props)
  expect(document.querySelector('[role="dialog"]')).not.toBeNull()
  await act(async () => {
    painted(new Blob(['late'], { type: 'image/png' }))
    await later()
  })
  await gone()
  expect(document.querySelector('[role="dialog"]')).toBeNull()
  expect(await list()[0].file?.text()).toBe('late')
})

// Prevents: marks lost because another chat was opened by keyboard.
it('opens again with its marks when the composer went away meanwhile', async () => {
  const props = await open()
  props.onChange(marks)
  await act(async () => root.unmount())
  draw.shown = null
  await mount()
  expect(draw.shown).toMatchObject({ picture: shot.file, drawing: marks })
  await close(draw.shown as unknown as DrawOnPictureProps)
  expect(await list()[0].file?.text()).toBe('painted')
})

// Prevents: a painting that ends late writing the old composer's list.
it('changes nothing in a composer that is gone when the painting ends', async () => {
  let painted = (_: Blob) => {}
  draw.paint.mockReturnValue(
    new Promise<Blob>((resolve) => {
      painted = resolve
    }),
  )
  const props = await open()
  props.onChange(marks)
  await press(props)
  await act(async () => root.unmount())
  await act(async () => {
    painted(new Blob(['late'], { type: 'image/png' }))
    await later()
  })
  expect(onAttachmentsChange).not.toHaveBeenCalled()
})

// Prevents: a phone's keyboard over the chat, and on a computer the next
// letters written nowhere.
it('takes the caret after closing, unless it is a phone', async () => {
  for (const phone of [false, true]) {
    touch = phone
    await act(async () => root.unmount())
    shot = picture('shot', 'image.png')
    await mount()
    const editor = document.querySelector('[contenteditable=true]') as unknown
    const asked = vi.spyOn(
      (editor as { __lexicalEditor: LexicalEditor }).__lexicalEditor,
      'focus',
    )
    draw.shown = null
    const props = await open()
    props.onChange(marks)
    await close(props)
    // It comes with a later frame, which takes its time on a slow machine.
    if (!phone) await vi.waitFor(() => expect(asked).toHaveBeenCalled(), 4_000)
    await act(later)
    expect(asked).toHaveBeenCalledTimes(phone ? 0 : 1)
  }
})

// Prevents: a send that waited for the chat going out under the dialog.
it('sends nothing while somebody draws', async () => {
  const claimDraftSend = vi.fn(() => 'look')
  const chat = { initialText: 'look', holdSubmit: true, claimDraftSend }
  await act(async () => root.unmount())
  await mount({ ...chat, submitBlocked: true })
  const props = await open()
  props.onChange(marks)
  await render({ ...chat, submitBlocked: false })
  expect(onSubmit).not.toHaveBeenCalled()
  await close(props)
  expect(onSubmit).toHaveBeenCalledOnce()
  const [{ attachments }] = onSubmit.mock.lastCall as [
    { attachments: Attachment[] },
  ]
  expect(await attachments[0].file?.text()).toBe('painted')
  expect(attachments.map((a) => typeof a.offset)).toEqual(['number', 'number'])
})

// Prevents: the picture without its marks sent by a send decided earlier.
it('drops a decided send when the marks can’t be painted', async () => {
  draw.paint.mockRejectedValue(new Error('too large'))
  let decided: string | undefined = 'look'
  const claimDraftSend = () => {
    const text = decided
    decided = undefined
    return text
  }
  const chat = { initialText: 'look', claimDraftSend }
  await act(async () => root.unmount())
  await mount({ ...chat, submitBlocked: true })
  const props = await open()
  props.onChange(marks)
  await render({ ...chat, submitBlocked: false })
  await close(props)
  expect(onSubmit).not.toHaveBeenCalled()
})
