import { Button, ShadcnProgress } from '@iii-dev/console-ui'
import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import type { Question } from '../lib/questions'
import { QuestionFrame } from './QuestionCard'

const PIECE = 512 * 1024

function readPiece(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).split(',')[1])
    reader.onerror = () => reject()
    reader.readAsDataURL(blob)
  })
}

function tooMuch(files: File[], multiple: boolean) {
  if (!multiple && files.length > 1) return 'Choose just one file.'
  if (files.length > 1000) return 'Choose at most 1,000 files.'
  if (files.some((file) => file.size > 200 * 1024 * 1024)) return 'Each file can be up to 200 MB.'
  if (files.reduce((sum, file) => sum + file.size, 0) > 1024 ** 3) return 'Choose up to 1 GB in total.'
  return null
}

export function FileChoice({ question }: { question: Question }) {
  const { ask, paused } = question
  const input = useRef<HTMLInputElement>(null)
  const cancelButton = useRef<HTMLButtonElement>(null)
  const stopped = useRef(false)
  const [progress, setProgress] = useState<number | null>(null)
  const uploading = progress !== null
  const [cancelling, setCancelling] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const closing = cancelling || confirming
  const [error, setError] = useState<string | null>(null)

  const clear = useCallback(() => {
    if (input.current) input.current.value = ''
    setProgress(null)
  }, [])

  const cancel = useCallback(() => {
    if (closing) return
    stopped.current = true
    clear()
    setCancelling(true)
  }, [closing, clear])

  // Even offline, Cancel stops this transfer immediately. Only tell the
  // worker once it confirms this question is still open.
  useLayoutEffect(() => {
    if (!cancelling || question.paused) return
    void question.answer({ ok: false }).catch(() => {
      setError('Couldn’t cancel. Try again.')
      setCancelling(false)
    })
  }, [cancelling, question])

  useLayoutEffect(() => {
    const field = input.current
    field?.addEventListener('cancel', cancel)
    return () => field?.removeEventListener('cancel', cancel)
  }, [cancel])

  function choose() {
    if (closing || paused || uploading) return
    setError(null)
    void question.answer({ holding: true }).catch(() => setError('Couldn’t keep the question open.'))
    input.current?.click()
  }

  useLayoutEffect(() => {
    const field = input.current
    return () => {
      if (field) field.value = ''
    }
  }, [])

  // On reconnect the worker must first confirm the same question. Starting
  // again at file 0, byte 0 replaces any partial choice on the worker.
  useLayoutEffect(() => {
    if (question.paused) setConfirming(false)
    if (!uploading || question.paused) return
    let active = true
    stopped.current = false
    const running = () => active && !stopped.current
    const files = Array.from(input.current?.files ?? [])
    const total = files.reduce((sum, file) => sum + file.size, 0)
    async function upload() {
      let sent = 0
      setProgress(0)
      for (const [n, file] of files.entries()) {
        const name = question.ask.folder ? file.webkitRelativePath : file.name
        const size = file.size
        // An empty file too has a first piece.
        for (let at = 0; at < size || at === 0; at += PIECE) {
          const part = file.slice(at, at + PIECE)
          const data = await readPiece(part)
          if (!running()) return
          const taken = await question.file({ n, name, size, at, data })
          if (!running() || !taken) return
          sent += part.size
          setProgress(total ? Math.floor((sent / total) * 100) : 100)
        }
      }
      if (!running() || files.length === 0) return
      setConfirming(true)
      await question.answer({ ok: true })
    }
    void upload().catch(() => {
      if (!running()) return
      clear()
      setConfirming(false)
      setError('The files didn’t get through. Choose them again.')
    })
    return () => {
      active = false
    }
  }, [uploading, question, clear])

  return (
    <QuestionFrame
      question={question}
      onSubmit={choose}
      onEscape={cancel}
      error={error}
      buttons={
        <>
          <Button
            ref={cancelButton}
            type="button"
            variant="secondary"
            size="sm"
            disabled={closing}
            data-first={uploading || undefined}
            onClick={cancel}
          >
            Cancel
          </Button>
          {!uploading ? (
            <Button type="submit" variant="primary" size="sm" disabled={closing || paused} data-first>
              {ask.folder ? 'Choose folder' : ask.multiple ? 'Choose files' : 'Choose file'}
            </Button>
          ) : null}
        </>
      }
    >
      <input
        type="file"
        ref={input}
        className="br-ui-visually-hidden"
        tabIndex={-1}
        aria-hidden
        accept={ask.accept?.join(',')}
        multiple={ask.multiple}
        capture={ask.capture}
        {...(ask.folder ? { webkitdirectory: '' } : {})}
        onChange={(event) => {
          const files = Array.from(event.currentTarget.files ?? [])
          if (!files.length) return
          const problem = tooMuch(files, !!ask.multiple)
          setError(problem)
          if (problem) return clear()
          cancelButton.current?.focus()
          setProgress(0)
        }}
      />
      {uploading ? (
        <div className="br-ui-ask-progress">
          <span role="status">Sending {progress}%</span>
          <ShadcnProgress value={progress} aria-hidden />
        </div>
      ) : null}
    </QuestionFrame>
  )
}
