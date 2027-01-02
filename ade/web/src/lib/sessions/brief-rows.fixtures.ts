const line = 'const answer = 42 // a line of the file\n'
const entry = (n: number) => ({
  name: `file-${n}.ts`,
  path: `/work/src/file-${n}.ts`,
  kind: 'file',
  size: 1_000 + n,
})
const entries = Array.from({ length: 90 }, (_, n) => entry(n))
const matches = entries.map(({ path }, n) => ({ path, line: n, text: line }))

const text = line.repeat(180)
const command = { exit_code: 0, stdout: text, stderr: '', timed_out: false }
const jobs = entries.map(({ name }) => ({
  id: name,
  status: 'done',
  exit_code: 0,
}))
const listing = { entries, total: entries.length }
const read = { content: text, size: text.length }
const grep = {
  matches: matches.map(({ path, line, text }) => ({
    path,
    line,
    content: text,
  })),
  truncated: false,
}
const sed = {
  results: entries.map(({ path }) => ({
    path,
    replacements: 1,
    success: true,
  })),
}
const columns = [{ name: 'name', type: 'text' }]
const query = {
  columns,
  rows: entries,
  row_count: entries.length,
  truncated: false,
}
const steps = entries.map(() => ({
  function: 'shell::exec',
  chars: text.length,
}))
const results = steps.slice(0, 6).map((step, i) => ({
  ...step,
  id: String(i),
  status: 'ok',
  result: command,
}))
const page = { url: 'https://example.org', html: text, content: text }
const elements = entries.map(({ name }) => ({
  role: 'link',
  label: name,
  ref: name,
}))
const links = entries.map(({ name }) => `${page.url}/${name}`)
const transaction = { committed: true, results: [{ rows: [links] }] }
const found = { items: links.map((href) => ({ tag: 'a', href })) }
const list = {
  value: entries.map(({ name }, number) => ({ number, title: name })),
}
const view = { value: { number: 1, body: text } }
const memories = entries.map(({ name }) => ({ id: name, text: line }))
const servers = entries.map(({ name }) => ({
  name,
  state: 'ready',
  tools: [name],
}))
const functions = entries.map(({ name }) => ({
  function_id: name,
  description: line,
}))
const body = { text, chars: text.length }

/** What each function answers, longer than a brief leaves whole. */
export const outputs: Record<string, unknown[]> = {
  'coder::read-file': [
    {
      path: '/work/a.ts',
      content: line.repeat(90),
      is_utf8: true,
      total_lines: 90,
      more_lines: false,
    },
    {
      results: [1, 2, 3].map((n) => ({
        path: `/work/${n}.ts`,
        success: true,
        content: line.repeat(40),
      })),
    },
  ],
  'coder::search': [
    { content_matches: matches, path_matches: entries, truncated: true },
    { content_matches: matches, truncated: false },
  ],
  'coder::tree': [
    {
      path: '/work/src',
      root: { name: 'src', kind: 'dir', children: entries },
    },
  ],
  'coder::list-folder': [
    {
      path: '/work/src',
      entries,
      page: 1,
      page_size: 90,
      total: 90,
      has_more: false,
    },
  ],
  'coder::change-diff': [{ old_contents: text, new_contents: line + text }],
  'shell::exec': [command],
  'shell::exec_bg': [{ job_id: 'j', argv: ['sh', '-c', text] }],
  'shell::status': [{ job: { ...command, status: 'done' } }],
  'shell::list': [{ jobs, count: jobs.length }],
  'shell::fs::ls': [listing],
  'shell::fs::read': [read],
  'shell::fs::grep': [grep],
  'shell::fs::sed': [sed],
  'shell::workspace::list': [listing],
  'shell::turns::get': [{ turn: { files: entries } }],
  'shell::turns::list': [{ turns: [{ files: entries }] }],
  'shell::pty::sessions': [{ sessions: jobs }],
  'database::query': [query],
  'database::transactionQuery': [query],
  'database::runStatement': [query],
  'database::executeBatch': [transaction],
  'database::transaction': [transaction],
  'database::browseTable': [{ ...query, total: 1200 }],
  'database::listTables': [{ tables: entries, count: entries.length }],
  'database::listDatabases': [{ databases: entries }],
  'database::describeTable': [{ columns: entries, indexes: [] }],
  'database::describeSchema': [{ tables: entries, truncated: true }],
  'database::schemaDiagram': [{ nodes: entries, edges: [], isolated: [] }],
  'database::columnStats': [{ columns: entries }],
  'database::distinctValues': [{ values: entries }],
  'database::explain': [{ warnings: [], raw: text }],
  'database::history': [{ entries: [{ sql: text }] }],
  'database::listSavedQueries': [{ queries: [{ sql: text }] }],
  'fp::pipe': [{ steps, value_preview: text }],
  'fp::batch': [
    { ok: true, completed: results.length, failed: 0, results, warnings: [] },
  ],
  'fp::get': [{ value: entries }],
  'fp::getOr': [{ value: entries }],
  'fp::map': [{ value: entries }],
  'fp::filter': [{ value: entries }],
  'fp::take': [{ value: entries }],
  'fp::drop': [{ value: entries }],
  'fp::uniq': [{ value: entries }],
  'fp::uniqBy': [{ value: entries }],
  'fp::differenceBy': [{ value: entries }],
  'fp::compact': [{ value: entries }],
  'fp::flatten': [{ value: entries }],
  'fp::sortBy': [{ value: entries }],
  'fp::reverse': [{ value: entries }],
  'fp::split': [{ value: links }],
  'fp::join': [{ value: text }],
  'fp::groupBy': [{ value: { files: entries } }],
  'browser::snapshot': [{ url: page.url, tree: text, truncated: true }],
  'browser::elements': [{ elements, text }],
  'browser::run': [{ status: 'done', steps: [], page: { elements, text } }],
  'browser::evaluate': [{ ok: true, value: links }],
  'browser::execute': [{ ok: true, result: text, logs: [line] }],
  'browser::dom::read': [{ root: { tag: 'body', children: elements } }],
  'browser::styles::read': [
    { properties: [{ name: 'background', value: text }] },
  ],
  'browser::console::read': [{ entries: matches, last_seq: 90 }],
  'browser::network::read': [{ entries: links.map((url) => ({ url })) }],
  'browser::history::list': [{ visits: links.map((url) => ({ url })) }],
  'browser::downloads::list': [{ downloads: entries }],
  'browser::sessions::list': [{ sessions: entries }],
  'browser::tabs::list': [{ tabs: links.map((url) => ({ url })) }],
  'browser::cookies::list': [{ cookies: entries }],
  'browser::pdf': [{ ok: true, data: 'A'.repeat(5000), file_name: 'page.pdf' }],
  'browser::download': [
    { ok: true, data: 'A'.repeat(5000), file_name: 'page.zip' },
  ],
  'browser::fetch': [page],
  'browser::auto-fetch': [page],
  'browser::dynamic-fetch': [page],
  'browser::stealthy-fetch': [page],
  'browser::session-fetch': [page],
  'browser::extract': [{ extracted: { links } }],
  'browser::css': [{ result: links }],
  'browser::xpath': [{ result: links }],
  'browser::regex': [{ result: links }],
  'browser::find': [found],
  'browser::find-by-text': [found],
  'browser::find-by-regex': [found],
  'browser::find-similar': [found],
  'browser::describe': [{ found: true, element: { html: text } }],
  'browser::to-markdown': [{ format: 'markdown', content: text }],
  'browser::crawl': [{ items: [page], warnings: [] }],
  'browser::crawl::items': [{ items: [page] }],
  'browser::map': [{ urls: links, sitemaps: [] }],
  'github::exec': [command],
  'github::api': [list, view],
  'github::pr::list': [list],
  'github::pr::view': [view],
  'github::pr::diff': [{ diff: text, truncated: false }],
  'github::pr::checks': [{ value: jobs }],
  'github::pr::files': [{ files: [{ patch: text }], threads: [], total: 1 }],
  'github::pr::attention': [{ threads: [{ body: text }], needs: [] }],
  'github::pr::event-detail': [{ detail: { body: text } }],
  'github::pr::artifacts': [{ artifacts: [{ excerpt: text }] }],
  'github::pr::artifact': [{ body: text, versions: [], media: [] }],
  'github::issue::list': [list],
  'github::issue::view': [view],
  'github::repo::list': [list],
  'github::repo::view': [{ value: { description: text } }],
  'github::repo::overview': [{ prs: list.value, issues: [], problems: [] }],
  'github::repo::choices': [{ labels: entries, people: [], milestones: [] }],
  'github::repo::recent': [{ repos: entries }],
  'github::repo::options': [{ options: entries }],
  'github::pending': [{ repos: entries, order: [], problems: [] }],
  'github::item': [{ body: text, talk: [], ties: [] }],
  'github::run::list': [list],
  'github::run::view': [{ value: { jobs } }],
  'github::run::failed-log': [{ steps: [{ job: 'build', lines: [text] }] }],
  'github::workflow::list': [list],
  'github::release::list': [list],
  'github::release::view': [view],
  'github::search::code': [list],
  'github::search::issues': [list],
  'github::search::prs': [list],
  'github::search::repos': [list],
  'memory::get': [{ memory: { text } }],
  'memory::list': [{ memories, total: 100 }],
  'memory::recall': [{ memories, retrieval: 'lexical' }],
  'memory::preview': [
    { memories, pinned_skipped: [], system_prompt_section: text },
  ],
  'memory::journal': [{ entries: memories, total: 100 }],
  'memory::transcript': [{ lines: [{ text }] }],
  'memory::tags': [{ tags: entries }],
  'memory::bank::list': [{ banks: entries }],
  'memory::rule::list': [{ rules: [{ text }] }],
  'memory::rest': [{ status_code: 200, body: { memories } }],
  'mcp-client::servers::list': [{ servers }],
  'mcp-client::managed::list': [{ servers, templates: [] }],
  'mcp-client::process::logs': [{ lines: [{ text }], dropped: 50 }],
  'sandbox::exec': [command],
  'sandbox::run': [{ ...command, success: true }],
  'sandbox::list': [{ sandboxes: jobs }],
  'sandbox::fs::ls': [listing],
  'sandbox::fs::read': [read],
  'sandbox::fs::grep': [grep],
  'sandbox::fs::sed': [sed],
  'sandbox-code-runner::run': [{ ...command, success: true }],
  'sandbox-code-runner::list_runtimes': [{ runtimes: jobs }],
  'code-runner::run': [{ ...command, success: true, result: links }],
  'engine::functions::list': [{ functions }],
  'engine::functions::info': [
    { functions },
    { ...functions[0], description: text },
  ],
  'engine::workers::list': [{ workers: entries }],
  'engine::workers::info': [{ functions, observers: [] }],
  'engine::observers::list': [{ observers: entries }],
  'engine::observers::get': [{ function_id: 'tick', args: { data: text } }],
  'harness::metrics': [{ by_session: entries, complete: true }],
  'harness::status': [{ status: 'completed', children: jobs }],
  'workflow::status': [{ status: 'completed', node_details: entries }],
  'workflow::node-result': [{ result: entries }],
  'state::get': [
    { files: entries },
    { type: 'image', data: Array(2000).fill(123456), tags: ['cover'] },
  ],
  'state::list': [entries],
  'state::list_keys': [{ keys: links }],
  'state::list_groups': [{ groups: links }],
  'router::models::list': [{ models: entries }],
  'directory::search_functions': [{ workers: [{ functions }], skills: [] }],
  'directory::skills::list': [{ skills: entries }],
  'directory::skills::get': [{ body: text }],
  'directory::skills::index': [{ body: text, workers_count: 20 }],
  'directory::system-prompts::list': [{ prompts: entries }],
  'directory::system-prompts::get': [{ body: text }],
  'directory::agents::list': [{ agents: entries }],
  'directory::registry::workers::list': [{ workers: entries }],
  'directory::registry::workers::info': [{ readme: text }],
  'pdf::to-markdown': [{ body, page_count: 1 }],
  'pdf::extract-text': [{ body }],
  'pdf::extract-items': [{ items: matches, count: matches.length }],
  'pdf::extract-regions': [{ pages: [{ regions: [{ text }] }] }],
}
