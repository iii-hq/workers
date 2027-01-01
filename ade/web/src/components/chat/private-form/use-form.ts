import { errorCode } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import {
  CHANGED,
  DEFER,
  FILL,
  GET,
  type Keep,
  type Refusal,
  record,
  refusal,
  terms,
  type Values,
  type View,
  validView,
} from './model'

const CHANGED_MESSAGE =
  'This form has changed. Look at it again before you save.'

type Read = View | 'loading' | 'gone' | 'unavailable' | 'other'
type Pending = 'Sending…' | 'Checking…' | 'Reading the form…'
type Answer = { values: Values; keep: Keep }

export function useForm(id: string, session: string) {
  const [attempt, retry] = useState(0)
  const [view, setView] = useState<Read>('loading')
  const [pending, setPending] = useState<Pending>()
  const [problem, setProblem] = useState<Refusal>()
  const [resume, setResume] = useState(false)
  const [offline, setOffline] = useState(false)
  const client = useRef<IiiClient | null>(null)
  const current = useRef(0)
  const sending = useRef(false)
  const mounted = useRef(false)

  const read = useCallback(
    async (shown?: View) => {
      const request = ++current.current
      try {
        const iii = client.current
        if (!iii) return
        const next = await iii.call(GET, { form_id: id }, { timeoutMs: 12000 })
        if (request !== current.current) return false
        setOffline(false)
        if (next === null) setView('gone')
        else if (record(next) && next.session_id !== session) setView('other')
        else if (!validView(next) || next.form_id !== id) setView('unavailable')
        else {
          if (!shown || terms(shown) !== terms(next)) {
            setView(next)
            if (shown) {
              setProblem({ message: CHANGED_MESSAGE })
              if (next.state === 'not_now' || next.state === 'refused')
                setResume(true)
            } else if (
              next.state === 'filled' ||
              next.state === 'lapsed' ||
              next.state === 'withdrawn'
            ) {
              setProblem(undefined)
            }
            return false
          }
          return true
        }
      } catch {
        if (request !== current.current) return false
        if (shown)
          setProblem({ message: 'Couldn’t check the form. Try again.' })
        // What was typed stays while the form can't be read for a moment.
        else
          setView((now) => (typeof now === 'string' ? 'unavailable' : now))
      }
      return false
    },
    [id, session],
  )

  useEffect(() => {
    mounted.current = true
    let active = true
    let dispose: (() => void) | undefined
    void getIiiClient()
      .then((iii) => {
        if (!active) return
        client.current = iii
        const fn = `iii::console::form::${attempt}::${Math.random().toString(36).slice(2)}`
        const off = iii.on(fn, (event) => {
          if (record(event) && event.form_id === id) void read()
        })
        const stop = iii.observe(
          { function_id: CHANGED, filters: { 'input.form_id': { $eq: id } } },
          `${fn}::${iii.browserId}`,
        )
        const disconnect = iii.addConnectionStateListener((state) => {
          if (state === 'connected') void read()
          else {
            current.current++
            setOffline(true)
          }
        })
        const visible = () => {
          if (document.visibilityState === 'visible') void read()
        }
        document.addEventListener('visibilitychange', visible)
        void read()
        dispose = () => {
          document.removeEventListener('visibilitychange', visible)
          disconnect()
          stop()
          off()
        }
      })
      .catch(() => {
        if (active) setView('unavailable')
      })
    return () => {
      active = false
      mounted.current = false
      current.current++
      client.current = null
      dispose?.()
    }
  }, [id, read, attempt])

  const send = async (answer?: Answer) => {
    const iii = client.current
    if (
      !iii ||
      sending.current ||
      offline ||
      typeof view === 'string' ||
      !mounted.current
    )
      return
    sending.current = true
    current.current++
    setProblem(undefined)
    setPending(answer ? 'Reading the form…' : 'Sending…')
    let refresh = false
    try {
      if (answer) {
        const checked = await read(view)
        if (!mounted.current || !checked) return
        setPending(view.checks ? 'Checking…' : 'Sending…')
      }
      refresh = true
      const reply = await iii.call(
        answer ? FILL : DEFER,
        { form_id: id, ...answer },
        { timeoutMs: 45000 },
      )
      if (!mounted.current) return
      if (answer && record(reply) && reply.refused) {
        setProblem(refusal(reply.refused, view, answer.values))
        refresh = false
      } else if (
        !record(reply) ||
        !['filled', 'lapsed', 'not_now', 'refused'].includes(
          String(reply.state),
        )
      ) {
        setProblem({
          message: 'No clear answer. Check the form before trying again.',
        })
      }
    } catch (error) {
      if (!mounted.current) return
      const denied = errorCode(error) === 'SECRET_FORBIDDEN'
      setProblem({
        message: denied
          ? 'This console can’t answer the form. Open it in the iii app.'
          : 'No clear answer. Check the form before trying again.',
      })
    } finally {
      if (mounted.current && refresh) {
        setPending('Reading the form…')
        await read()
      }
      sending.current = false
      if (mounted.current) setPending(undefined)
    }
  }
  return {
    view,
    pending,
    problem,
    resume,
    setResume,
    offline,
    send,
    retry: () => retry((n) => n + 1),
    clear: () => setProblem(undefined),
  }
}
