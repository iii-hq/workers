import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { Eye } from '@iii-workers/icons'
import { createEvalApi } from './src/api'
import { statusPresentation } from './src/model'
import { clock, rowTitle } from './src/page/monitor/shell-state'

const PAGE_ID = 'eval-benchmarks'
const PALETTE_ROWS = 30

export default function setup(host: Host) {
  const api = createEvalApi(host)

  host.pages.register({
    id: PAGE_ID,
    title: 'eval',
    resumable: true,
    render: pageFromModule<typeof import('./page-body')>(host, 'eval/page-body.js', {
      title: 'Session monitor',
      icon: <Eye size={16} aria-hidden />,
      className: 'eval-ui-shell',
    }),
  })

  host.commands?.register(PAGE_ID, [
    {
      id: 'open',
      title: 'Open eval',
      detail: 'Session monitor',
      keywords: ['monitor', 'analysis', 'sessions'],
      run: () => host.panels?.open({ pageId: PAGE_ID, context: {} }),
    },
    {
      id: 'analyze-session',
      title: 'Analyze a session…',
      detail: 'Run the session monitor on a finished session',
      keywords: ['analyze', 'monitor', 'session', 'suggestions'],
      run: () => host.panels?.open({ pageId: PAGE_ID, context: { type: 'analyze' } }),
    },
  ])

  host.palette?.registerSource({
    id: 'eval-analyses',
    title: 'Session monitor',
    kind: 'item',
    minQuery: 2,
    async search(query, { signal }) {
      const records = await api.list().catch(() => [])
      if (signal.aborted) return []
      const needle = query.trim().toLowerCase()
      return records
        .filter((record) =>
          [record.source_title, record.session_id, record.evaluation_id].some((field) =>
            field?.toLowerCase().includes(needle),
          ),
        )
        .slice(0, PALETTE_ROWS)
        .map((record) => ({
          id: record.evaluation_id,
          title: rowTitle(record),
          detail: `${statusPresentation(record).label} · ${record.session_id}`,
          meta: clock(record.created_at),
          keywords: [record.session_id, record.evaluation_id],
          run: () =>
            host.panels?.open({
              pageId: PAGE_ID,
              context: { type: 'analysis', evaluationId: record.evaluation_id },
            }),
        }))
    },
  })
}
