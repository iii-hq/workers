// Replaces the harness in the middle of a turn.
//   node tests/swap.mjs <engine> <bin dir of the workers> [moment ..]
import { run, assert, until, text, calls, sleep } from './stack.mjs';

const swap = (moment) => async (begin) => {
  // The model and the function answer when the test lets them.
  const gate = {}, open = {}; for (const g of ['model', 'call']) gate[g] = new Promise((r) => (open[g] = r));
  const s = await begin([async () => { await gate.model; return calls(['c1', 'test::slow']); }, text('done')]), { t, asked } = s;
  let ran = 0; await t.fn('test::slow', async () => { ran++; await gate.call; return text('slept'); });
  const { session_id } = await s.send({ message: 'Go.', options: { functions: { allow: ['test::slow'], expose: 'native' } } });
  await until('the model is asked', () => asked.length === 1);
  if (moment !== 'model') { open.model(); await until('the call runs', () => ran === 1); }

  // The new one starts beside the old one and takes the name; the old one goes on with what it runs.
  const o = await t.call('engine::workers::handover', { action: 'open', name: 'harness' }); assert(o.result, JSON.stringify(o.error));
  const fresh = s.harness(2);
  const moved = t.call('engine::workers::handover', { action: 'complete', handover_id: o.result.handover_id, drain_timeout_ms: 20000 }, {}, 30000);
  await sleep(1000); await until('a harness answers', () => s.ask('harness::status', { session_id }));
  if (moment === 'stop') { await s.ask('harness::stop', { session_id }); await until('the stopped turn is over', async () => (await s.ask('harness::status', { session_id }))?.status === 'cancelled'); }
  else if (moment === 'kill') { s.old.kill('SIGKILL'); await sleep(300); }
  else assert((await s.send({ session_id, message: 'And this.' })).queued, 'a message in the middle of the turn waits');
  open.model(); open.call();
  const m = await moved; assert(m.result || moment === 'kill', 'handover: ' + JSON.stringify(m.error));
  if (moment !== 'kill') s.old.kill('SIGTERM');

  const end = await s.end(session_id), rows = await s.rows(session_id), roles = rows.map((r) => r.role).join(' ');
  const results = rows.filter((r) => r.role === 'function_result');
  assert(ran === 1, `the function ran ${ran} times`);
  assert(results.length === 1, `${results.length} results: ${roles}`);
  if (moment === 'stop') assert(end.status === 'cancelled' && results[0].is_error, JSON.stringify(end));
  else {
    assert(end.status === 'completed' && end.result === 'done', JSON.stringify(end));
    assert(!!results[0].is_error === (moment === 'kill'), JSON.stringify(results[0]));
    assert(moment === 'kill' || rows.filter((r) => r.role === 'user').length === 2, roles);
    assert(asked.length === 2, `the model was asked ${asked.length} times`);
  }
  await sleep(200); assert(s.over.length === 1, `the end was told ${s.over.length} times`);
  assert(fresh.exitCode === null, 'the new harness ended');
  return roles;
};
run(Object.fromEntries(['model', 'call', 'stop', 'kill'].map((m) => [m, swap(m)])), 49410);
