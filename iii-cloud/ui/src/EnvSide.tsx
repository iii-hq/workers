// What a branch that deploys by pull request needs before it can: the plan's blocking issues, read through
// `iii-cloud::api` (GET only), and the words for each.

import type { Host } from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import { useCloud } from './api'
import { Mono } from './parts'
import type { CloudPlan, PlanIssue, Status } from './types'

/** The plan of a branch that deploys by pull request: its blocking issues, or null when it can deploy (or isn't read). */
export function usePlanBlock(host: Host, status: Status, envId: string, read: boolean) {
  const plan = useCloud<CloudPlan>(host, status, envId, read ? '/plan' : null)
  const p = plan.data
  // Check again's presses, and how many a read has ended since; when iii cloud last answered: an answer that is the
  // same as before still says it was read again, and a read that failed says that instead.
  const asked = useRef(0)
  const [ended, setEnded] = useState(0)
  const [at, setAt] = useState<string | null>(null)
  useEffect(() => {
    if (plan.loading) return
    setEnded(asked.current)
    if (!plan.error) setAt(new Date().toISOString())
  }, [plan.loading])
  const issues = p && !p.can_deploy ? [...p.plan.issues, ...(p.plan.deploy_issues ?? [])].filter(blocks) : []
  return {
    issues: issues.length ? issues : null,
    source: p?.plan.source ?? null,
    again: {
      refetch: () => {
        asked.current += 1
        plan.refetch()
      },
      checking: asked.current > ended,
      at,
      error: plan.error,
    },
  }
}
export type Again = ReturnType<typeof usePlanBlock>['again']

const blocks = (i: PlanIssue) => i.severity === 'block'

/** Where an issue is ("api/worker-compose-prod.yaml:21") and what is wrong, in iii cloud's words. */
export function issueWords(i: PlanIssue): { where: string | null; what: string } {
  const file = i.location?.file ?? null
  const where = file ? `${file}${i.location?.line ? `:${i.location.line}` : ''}` : null
  const said = (i.context?.message || i.message || i.hint || '').trim()
  if (said) {
    // "container 'http': worker directory api/workers/http does not exist" reads as a sentence.
    const m = said.match(/^container '([^']+)': (.*)$/)
    const s = m ? `Container ${m[1]}: the ${m[2]}` : said
    return {
      where,
      what: `${s.charAt(0).toUpperCase()}${s
        .slice(1)
        .replace(/\.$/, '')
        .replace(/ does not exist$/, " doesn't exist")}.`,
    }
  }
  const words = i.code.toLowerCase().replace(/_/g, ' ')
  return { where, what: `${words.charAt(0).toUpperCase()}${words.slice(1)}.` }
}

/** The plan's blocking issues, one row each: where, what, and that the fix is in the repository. */
export function PlanIssues({ issues }: { issues: PlanIssue[] }) {
  return (
    <ul className="iii-cloud-planissues" aria-label="What blocks a deploy">
      {issues.map((i, n) => {
        const w = issueWords(i)
        return (
          <li key={`${i.code}-${n}`} className="iii-cloud-planissue">
            <Mono>{w.where ?? i.code}</Mono>
            <span className="iii-cloud-text">{w.what}</span>
            <span className="iii-cloud-desc">{i.kind === 'fix_in_repo' ? 'fix in the repo' : ''}</span>
          </li>
        )
      })}
    </ul>
  )
}
