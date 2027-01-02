// The provider fails, and something happens before the model is asked again.
//   node tests/recover.mjs <engine> <bin dir of the workers> [test ..]
import { run, assert, until, text, sleep } from './stack.mjs';

const cut = { ...text('Half'), fails: 'transient' }, GO = { message: 'Go.' };
const waits = (s, session_id) => until('the pause', async () => (await s.t.call('session::messages', { session_id, include_custom: true })).result?.messages.some((m) => m.custom?.data?.status === 'recovering'));
const anew = async (s) => { s.old.kill('SIGKILL'); await sleep(300); s.harness(2); };
const said = (d) => d.messages.map((m) => m.content.map((b) => b.text).join('')).join(' | ');

run({
  // The pause is written down, so another harness goes on after it.
  async crash(begin) {
    const s = await begin([cut, text('done')]), { session_id } = await s.send(GO);
    await waits(s, session_id); await anew(s);
    const end = await s.end(session_id), roles = (await s.rows(session_id)).map((r) => r.role).join(' ');
    assert(end.status === 'completed' && end.transient_resumes === 1 && s.asked.length === 2, JSON.stringify(end));
    assert(roles === 'user assistant user assistant', roles);
    await sleep(300); assert(s.over.length === 1, `the end was told ${s.over.length} times`);
    return roles;
  },
  async stop(begin) {
    const s = await begin([cut, text('done')]), { session_id } = await s.send(GO);
    await waits(s, session_id); const at = Date.now(); await s.ask('harness::stop', { session_id });
    const end = await s.end(session_id), took = Date.now() - at;
    assert(end.status === 'cancelled' && took < 1500, `${end.status} after ${took} ms`);
    await sleep(3000); assert(s.asked.length === 1 && s.over.length === 1, `asked ${s.asked.length}, told ${s.over.length}`);
    return `over after ${took} ms`;
  },
  async message(begin) {
    const s = await begin([cut, text('done')]), { session_id } = await s.send(GO);
    await waits(s, session_id); await s.send({ session_id, message: 'And this.' });
    const end = await s.end(session_id);
    assert(end.status === 'completed' && s.asked.length === 2 && said(s.asked[1]).endsWith('| And this.'), said(s.asked[1]));
    return said(s.asked[1]).slice(-20);
  },
  // The model is not shown the half of the reply that it is asked for again.
  async stream(begin) {
    const s = await begin([{ ...text('Half'), hangs: new Promise(() => {}) }, text('done')]), { session_id } = await s.send(GO);
    await until('the first words', async () => JSON.stringify(await s.rows(session_id)).includes('Half')); await anew(s);
    const end = await s.end(session_id), rows = await s.rows(session_id);
    assert(end.status === 'completed' && said(s.asked[1]) === 'Go.', said(s.asked[1]));
    assert(rows.length === 2 && rows[1].content[0].text === 'done', JSON.stringify(rows));
    return said(s.asked[1]);
  },
}, 49430);
