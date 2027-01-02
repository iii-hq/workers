// What a conversation knows of itself: agent profiles, preloaded functions and skills, and what it hears when they change.
//   node tests/agents.mjs <engine> <bin dir of the workers> [test ..]
import { createHash } from 'node:crypto';
import { run, assert, text, calls, until } from './stack.mjs';

const schema = (...names) => ({ request_format: { type: 'object', title: 'T', properties: Object.fromEntries(names.map((n) => [n, { type: 'string' }])) } });
const shape = { description: 'x', hidden: false, options: [], unknown_functions: [], unknown_skills: [], functions: [], skills: [] };
/// A directory that the test can change.
async function directory(s, profiles, skills = {}) {
  const d = { profiles, skills };
  await s.t.fn('directory::agents::get', async ({ id }) => { if (!d.profiles[id]) throw new Error(`D410: no agent profile ${id}`); return { ...shape, id, name: id, ...d.profiles[id] }; });
  await s.t.fn('directory::skills::list', async () => ({ skills: Object.keys(d.skills).map((id) => ({ id, title: id, description: `About ${id}`, disable_model_invocation: false })) }));
  await s.t.fn('directory::skills::get', async ({ id }) => ({ id, body: d.skills[id] }));
  await s.t.fn('directory::skills::on-change', async (x) => x);
  await until('the directory', async () => (await s.t.call('engine::functions::info', { function_ids: ['directory::skills::on-change'] })).result?.functions.every((f) => !f.error));
  // The harness observes it already, and waits until this worker says that it knows.
  const was = s.t.frames.find((f) => f.type === 'functionregistered' && f.id === 'directory::skills::on-change');
  for (const o of was.observers) s.t.raw({ type: 'observerack', function_id: was.id, namespace: was.namespace, id: o.id, revision: was.revision });
  return d;
}
const refused = async (s, d, why) => { const r = await s.t.call('harness::send', { model: 'm', ...d }); assert(JSON.stringify(r.error ?? '').includes(why), `not refused with "${why}": ${JSON.stringify(r)}`); };
const turn = async (s, d) => { const { session_id } = await s.send(d); const end = await s.end(session_id); assert(end.status === 'completed', JSON.stringify(end)); return session_id; };
const notices = (r) => r.messages.filter((m) => m.role === 'user').flatMap((m) => m.content).map((b) => b.text);
const lead = { system_prompt: 'You lead.', functions: ['shop::order'], skills: ['greet'] };

run({
  async shared(begin) {
    const s = await begin(Array(3).fill(text('ok'))); await s.t.fn('shop::order', async () => ({}), schema('sku'));
    const d = await directory(s, { lead }, { greet: 'Say hello.', other: 'x' });
    const a = await turn(s, { message: 'one', options: { agent: 'lead' } }); await turn(s, { message: 'two', options: { agent: 'lead' } });
    d.profiles.lead = { ...lead, system_prompt: 'You follow.' }; await turn(s, { message: 'more', session_id: a });
    for (const q of s.asked) {
      const [head, tail] = q.system_sections; assert(q.system_sections.length === 2 && head.cache_boundary === true && tail.cache_boundary === false, JSON.stringify(q.system_sections));
      assert(q.system_prompt === `${head.text}\n\n${tail.text}` && tail.text.startsWith('Your session id is '), q.system_prompt);
      assert(q.cache_intent.surface_digest === 'sha256:' + createHash('sha256').update(head.text).digest('hex'), 'the digest');
      assert(head.text === s.asked[0].system_sections[0].text, 'one profile, one head, also after the profile was edited');
    }
    const at = ['You lead.', '<preloaded_functions>', '### `shop::order`', '<skill id="greet">\nSay hello.', '<available_skills>', '- **other**'].map((x) => s.asked[0].system_prompt.indexOf(x));
    assert(at.every((x, i) => x >= 0 && x > (at[i - 1] ?? -1)), JSON.stringify(at));
    assert(!s.asked[0].system_prompt.includes('ONLY these functions'), 'an agent may call everything by default');
    assert((await s.ask('session::get', { session_id: a })).meta.metadata.agent_profile.id === 'lead', 'the session shows its agent');
    return 'three requests';
  },
  async changes(begin) {
    const s = await begin(Array(3).fill(text('ok'))); await s.t.fn('shop::order', async () => ({}), schema('sku'));
    const d = await directory(s, { lead }, { greet: 'Say hello.' });
    const id = await turn(s, { message: 'one', options: { agent: 'lead' } });
    await s.t.fn('shop::order', async () => ({}), schema('sku', 'count')); d.skills.more = 'x'; await s.t.call('directory::skills::on-change', { op: 'create' });
    await new Promise((r) => setTimeout(r, 300));
    await turn(s, { message: 'two', session_id: id }); await turn(s, { message: 'three', session_id: id });
    const heard = notices(s.asked[2]);
    assert(heard.filter((t) => t.includes('changed: `shop::order`')).length === 1, 'the contract, once: ' + JSON.stringify(heard));
    assert(heard.filter((t) => t.includes('Available skills changed: added more')).length === 1, 'the skill, once: ' + JSON.stringify(heard));
    assert(s.asked[2].system_prompt === s.asked[0].system_prompt, 'the prompt stays');
    return 'each told once';
  },
  async held(begin) {
    const s = await begin([calls(['c1', 'shop::order']), text('ok'), calls(['c2', 'shop::order']), text('ok'), calls(['c3', 'shop::order']), text('ok')]); let ran = 0; await s.t.fn('shop::order', async () => { ran++; return {}; }, schema('sku'));
    await directory(s, { looker: { ...lead, functions_policy: { allow: ['shop::look'], deny: [] } }, bad: { functions_policy: { deny: ['a::{b,c'] } } }, { greet: 'x' });
    const id = await turn(s, { message: 'one', options: { agent: 'looker', functions: { allow: ['*'] } } });
    await turn(s, { message: 'wider', session_id: id, options: { functions: { allow: ['*'] } } });
    assert(ran === 0, 'a later send does not widen it'); assert(s.asked[0].system_prompt.includes('do not call: `shop::order`'), 'the prompt says so');
    await turn(s, { message: 'another', session_id: id, options: { system_prompt: 'You are free.', system_prompt_strategy: 'override', functions: { allow: ['*'] } } });
    assert(ran === 1, 'a prompt of its own ends the profile'); assert(s.asked[4].system_prompt.startsWith('You are free.'), s.asked[4].system_prompt.slice(0, 80));
    await refused(s, { message: 'x', options: { agent: 'bad' } }, 'can not be held'); await refused(s, { message: 'x', options: { agent: 'none' } }, 'D410');
    await refused(s, { message: 'x', session_id: id, options: { agent: 'looker' } }, 'only for a new session'); await refused(s, { message: 'x', options: { agent: 'looker', system_prompt: 'y' } }, 'whole system prompt');
    return 'held, and refused with the reason';
  },
  async extend(begin) {
    const more = (id) => calls(['x' + Math.random(), 'agent_call', { function: 'harness::agent::extend', payload: { profile: id } }]);
    const s = await begin([more('tester'), more('tester'), more('lead'), text('ok'), more('tester'), text('ok')]); await s.t.fn('shop::order', async () => ({}), schema('sku')); await s.t.fn('shop::test', async () => ({}), schema('sku'));
    await directory(s, { lead, tester: { system_prompt: 'You test.', functions: ['shop::order', 'shop::test'] } }, { greet: 'x' });
    const id = await turn(s, { message: 'one', options: { agent: 'lead' } }), p = s.asked.map((q) => q.system_prompt);
    assert(!p[0].includes('You test.') && p[1].startsWith(s.asked[0].system_sections[0].text) && p[1].includes('You test.') && p[3] === p[1], 'it joins once, behind');
    assert(p[1].split('### `shop::order`').length === 2 && p[1].includes('### `shop::test`'), 'no contract twice');
    const got = (await s.rows(id)).filter((r) => r.role === 'function_result');
    assert(JSON.parse(got[0].content[0].text).extended === true && JSON.parse(got[1].content[0].text).extended === false && got[2].is_error, JSON.stringify(got));
    const plain = await turn(s, { message: 'no agent', options: { functions: { allow: ['*'] } } });
    assert((await s.rows(plain)).some((r) => r.is_error), 'only an agent takes another');
    return 'added, known already, refused';
  },
  async child(begin) {
    const spawn = (d) => calls(['s' + Math.random(), 'harness::spawn', d]), last = (d) => notices(d).at(-1) ?? '', results = (d) => d.messages.filter((m) => m.role === 'function_result');
    const task = 'Count with `shop::count`, not `no::no`.'; let kid;
    const reply = (d) => {
      if (last(d).includes('[notification]')) return text('thanks');
      if (last(d) === task || last(d) === 'Once more.') return text('counted');
      if (last(d) === 'lead') return [calls(['x', 'agent_call', { function: 'harness::agent::extend', payload: { profile: 'tester' } }]), spawn({ task })][results(d).length] ?? text('waiting');
      if (last(d) === 'again') return results(d).at(-1).content[0].text.includes('child_session_id') && results(d).length > 2 ? text('waiting') : spawn({ task: 'Once more.', session_id: kid, agent: 'tester', display: { name: 'Other' } });
      return results(d).some((r) => r.is_error) ? text('no') : spawn({ task: 'x', agent: 'gone' });
    };
    const s = await begin(Array(20).fill(reply)); for (const f of ['shop::order', 'shop::test', 'shop::count']) await s.t.fn(f, async () => ({}), schema('sku'));
    const d = await directory(s, { lead: { ...lead, name: 'Lead', icon: 'code', color: 'orange', reasoning_effort: 'high' }, tester: { system_prompt: 'You test.', functions: ['shop::order', 'shop::test'] } }, { greet: 'Say hello.' });
    const child = (said, n = 1) => until('the child', () => { const all = s.asked.filter((q) => last(q) === said); return all.length >= n && all[n - 1]; });
    const id = await turn(s, { message: 'lead', options: { agent: 'lead', thinking_level: 'low' } }), q = await child(task);
    const sections = q.system_sections.map((x) => x.text); assert(sections.length === 3, JSON.stringify(sections));
    for (const part of ['You lead.', 'You test.', '### `shop::test`', '<skill id="greet">']) assert(sections[0].includes(part), 'the child lacks ' + part);
    assert(sections[0].split('### `shop::order`').length === 2, 'no contract twice');
    assert(sections[1].includes('preloaded for this sub-agent task') && sections[1].includes('### `shop::count`') && !sections[1].includes('shop::order') && !sections[1].includes('no::no'), sections[1]);
    assert(q.thinking_level === 'high', 'the effort of its profile counts before that of its parent: ' + q.thinking_level);
    const tree = async (x) => (await s.ask('harness::session-tree', { root_session_id: x })).sessions; kid = (await tree(id))[1].session_id;
    const { meta } = await s.ask('session::get', { session_id: kid });
    assert(meta.title === 'Lead' && JSON.stringify(meta.metadata.subagent_display) === '{"color":"neutral","icon":"code","name":"Lead"}' && meta.metadata.agent_profile.id === 'lead', JSON.stringify(meta));
    await until('the report', () => s.asked.some((x) => last(x).includes('[notification] child Lead finished'))); await s.end(kid); await s.end(id);
    await turn(s, { message: 'again', session_id: id }); const then = await child('Once more.');
    assert(then.system_prompt.startsWith('You test.') && !then.system_prompt.includes('You lead.') && then.messages.length > 1, 'a child that is done takes another profile with its next task');
    assert((await s.ask('session::get', { session_id: kid })).meta.title === 'Lead', 'and keeps its name');
    const other = await turn(s, { message: 'x', options: { agent: 'lead' } });
    assert((await s.rows(other)).some((r) => r.is_error && r.content[0].text.includes('D410')) && (await tree(other)).length === 1, 'a profile that is not there starts no child');
    return 'its parent\'s profiles, its look, its contracts';
  },
  async picked(begin) {
    const s = await begin(Array(4).fill(text('ok'))); await directory(s, { lead: { system_prompt: 'You lead.', reasoning_effort: 'high' } });
    const row = { id: 'm', provider: 'p', context_window: 200000, max_output_tokens: 8000, reasoning_efforts: [{ effort: 'none' }, { effort: 'low' }, { effort: 'high' }] };
    await s.t.fn('router::models::get', async ({ id }) => ({ model: id === 'm' ? row : null }));
    const sent = await s.send({ message: 'one', options: { agent: 'lead', reasoning: 'lowest', provider_options: { p: { speed: 'fast' } } }, session: { metadata: { profile_args: { lead: { depth: '2' } } } } }); await s.end(sent.session_id);
    assert(sent.reasoning.thinking_level === 'low' && sent.reasoning.reasoning_effort === 'low', JSON.stringify(sent));
    assert(s.asked[0].thinking_level === 'low' && JSON.stringify(s.asked[0].provider_options) === '{"p":{"reasoning_effort":"low","speed":"fast"}}', JSON.stringify(s.asked[0].provider_options));
    assert(s.asked[0].system_prompt.includes('Composer args: depth=2 '), 'what was picked is in the prompt');
    await s.t.call('session::patch-meta', { session_id: sent.session_id, set: { profile_args: { lead: {} } } });
    await turn(s, { message: 'two', session_id: sent.session_id });
    assert(s.asked[1].thinking_level === 'low' && s.asked[1].system_prompt === s.asked[0].system_prompt && notices(s.asked[1]).some((t) => t.includes('Composer args: none')), 'the effort stays, and cleared picks are told');
    await turn(s, { message: 'plain', options: { agent: 'lead' } }); assert(s.asked[2].thinking_level === 'high', 'the profile decides when the send does not');
    await refused(s, { message: 'x', options: { reasoning: 'lowest', thinking_level: 'low' } }, 'names the effort itself'); await refused(s, { message: 'x', model: 'other', options: { reasoning: 'lowest' } }, 'no catalog row');
    return 'effort and settings';
  },
  async prompts(begin) {
    const s = await begin(Array(4).fill(text('ok'))); await s.t.fn('shell::exec', async () => ({}), schema('command'));
    await directory(s, {}); const fn = { functions: { allow: ['*'] } };
    await turn(s, { message: 'folder', options: { ...fn, metadata: { fs_scope: { root: '/tmp' } } } });
    await turn(s, { message: 'more', options: { ...fn, system_prompt: 'And be brief.' } });
    await turn(s, { message: 'none', options: { ...fn, system_prompt_strategy: 'disabled' } });
    const [folder, more, none] = s.asked;
    assert(folder.system_sections.length === 3 && folder.system_sections[1].cache_boundary && folder.system_sections[1].text.includes('### `shell::exec`') && !folder.system_sections[1].text.includes('coder::tree'), JSON.stringify(folder.system_sections?.slice(1)));
    assert(more.system_sections[0].text === folder.system_sections[0].text + '\n\nAnd be brief.', 'it joins the built-in prompt'); assert(!none.system_prompt, 'no prompt: ' + none.system_prompt);
    const { parts } = await s.ask('harness::system-prompt::get', { session_id: 'new', selected_prompt: { name: 'mine', body: 'Mine.' } });
    assert(parts.map((p) => p.kind).join() === 'built_in,selected,runtime', JSON.stringify(parts.map((p) => p.kind)));
    return 'folder, added, disabled, preview';
  },
}, 49470);
