/**
 * Runs a bundle where the iii app would: in QuickJS (WebAssembly here), with the device VM's globals, its heap
 * cap and its deadlines, through the SDK's own test host. It answers with what went wrong, or with an outline of
 * the screen, which is how a model that can't see the page knows what it drew.
 */

import { createTestHost } from '@iii-dev/native-ui/testing'

const MAX_OUTLINE = 90
/** Text that says something on its own in an outline. */
const SAID = ['title', 'subtitle', 'text', 'label', 'value', 'unit', 'detail', 'placeholder', 'name', 'icon']

/** `Page "Health"` › children, one per line, cut at MAX_OUTLINE lines. */
export function outlineOf(tree) {
  const lines = []
  let left = 0
  const visit = (node, depth) => {
    if (!node) return
    if (lines.length >= MAX_OUTLINE) {
      left++
      return
    }
    const props = node.props ?? {}
    const said = SAID.filter((k) => typeof props[k] === 'string' && props[k]).map((k) =>
      k === 'text' || k === 'title'
        ? JSON.stringify(props[k].slice(0, 60))
        : `${k}=${JSON.stringify(props[k].slice(0, 40))}`,
    )
    const points = Array.isArray(props.series)
      ? ` series=${Array.isArray(props.series[0]) ? props.series.length : 1}`
      : ''
    lines.push(`${'  '.repeat(depth)}${node.type}${said.length ? ` ${said.join(' ')}` : ''}${points}`)
    for (const kids of Object.values(node.slots ?? {})) for (const kid of kids) visit(kid, depth + 1)
  }
  visit(tree, 0)
  if (left) lines.push(`… and ${left} more`)
  return lines.join('\n')
}

/** `{ ok, problems, warnings, outline, bytes, nodes }` of a bundle mounted once, with its first second of timers. */
export async function checkBundle(bundle, { ns, env, now } = {}) {
  const problems = []
  const warnings = []
  let host
  try {
    // A browser's worker is slower than the build's Node, and the first run also warms the VM up.
    host = await createTestHost({ bundle, ns, strict: false, env, now, stepBudgetMs: 2000, loadBudgetMs: 4000 })
  } catch (err) {
    return { ok: false, problems: [err instanceof Error ? err.message : String(err)], warnings, outline: '', nodes: 0 }
  }
  try {
    const inst = await host.mount('root', {})
    await host.settle()
    await host.tick(1000)
    for (const e of host.exceptions) problems.push(`${e.where}: ${e.message}`)
    for (const e of host.errors ?? []) problems.push(e.message)
    for (const v of host.violations) warnings.push(v)
    for (const l of host.logs) if (l.level === 'warn' || l.level === 'error') warnings.push(l.message)
    const tree = host.tree(inst)
    if (!tree) problems.push('the root page rendered nothing')
    let nodes = 0
    const count = (n) => {
      if (!n) return
      nodes++
      for (const kids of Object.values(n.slots ?? {})) kids.forEach(count)
    }
    count(tree)
    const unique = (list) => [...new Set(list)]
    return {
      ok: problems.length === 0,
      problems: unique(problems).slice(0, 8),
      warnings: unique(warnings).slice(0, 12),
      outline: outlineOf(tree),
      nodes,
    }
  } catch (err) {
    problems.push(err instanceof Error ? err.message : String(err))
    return { ok: false, problems, warnings, outline: '', nodes: 0 }
  } finally {
    host.dispose()
  }
}
