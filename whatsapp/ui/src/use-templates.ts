import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useId, useState } from 'react'
import type { CloudTemplate, TemplatePage } from './cloud-model'

const LIST = 'whatsapp::cloud::templates::list'
const LIMIT = 50

export function useTemplates(host: Host, account: string, requested: boolean) {
  const instance = useId()
  // Switching the message type back and forth must not retry a failed read.
  const [started, setStarted] = useState(requested)
  if (requested && !started) setStarted(true)
  const [page, setPage] = useState<{ after: string | null; previous: CloudTemplate[] }>({ after: null, previous: [] })
  const list = useWorkerLive({
    iii: host.iii,
    sources: [],
    handlerId: `iii::whatsapp-ui::templates::${instance}`,
    remember: started ? [LIST, account, { limit: LIMIT, after: page.after }] : undefined,
    fetch: async () =>
      started ? host.iii.call<TemplatePage>(LIST, { limit: LIMIT, after: page.after ?? undefined }) : null,
  })
  const rows = [...page.previous, ...(list.data?.templates ?? [])]
  const templates = [...new Map(rows.map((item) => [item.id, item])).values()]
  const templateCursor = list.data?.next_cursor

  function loadTemplates(more = false) {
    if (list.loading) return
    if (more) {
      if (list.fresh && templateCursor) setPage({ after: templateCursor, previous: templates })
    } else if (page.after) setPage({ after: null, previous: [] })
    else list.refresh()
  }

  return {
    templates,
    templateCursor,
    templatesLoaded: !!list.data,
    loadingTemplates: started && list.loading,
    templateError: list.error,
    templatesFresh: started && list.fresh,
    loadTemplates,
  }
}
