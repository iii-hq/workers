// What a person sees of a reply while it comes, from a provider that opens no block before its words.
//   node tests/stream.mjs <engine> <bin dir of the workers> [scenario ..]
import { run, assert, same, text, calls } from './stack.mjs';

const partial = (...content) => ({ role: 'assistant', content, model: 'm', provider: 'p', timestamp: 1, stop_reason: 'end' });
/// Every state of the reply that the conversation tells its observers.
const watched = async (s) => { const seen = []; await s.t.fn('test::seen', async (d) => { const m = d.input.message; if (m?.streaming) seen.push(m.content); return {}; }); s.t.raw({ type: 'observe', id: 'seen', source: { function_id: 'session::on-message-updated' }, target: { function_id: 'test::seen' } }); return seen; };

run({
  async words(begin) {
    const s = await begin([{ ...text('Hi there'), frames: [{ type: 'thinking_start', partial: partial() }, { type: 'thinking_delta', delta: 'hm' }, { type: 'text_start', partial: partial({ type: 'thinking', text: 'hm' }) }, { type: 'text_delta', delta: 'Hi' }, { type: 'text_delta', delta: ' there' }] }]), seen = await watched(s);
    const { session_id } = await s.send({ message: 'Go' }); await s.end(session_id); const all = JSON.stringify(seen);
    assert(seen.some((c) => c.length === 1 && c[0].type === 'thinking' && c[0].text === 'hm'), 'the thought: ' + all); assert(seen.some((c) => c[1]?.text === 'Hi' && c[0].text === 'hm'), 'the first words: ' + all); return `${seen.length} states`;
  },
  async arguments(begin) {
    const call = { type: 'function_call', id: 'c', function_id: 'agent_call', arguments: {} };
    const s = await begin([{ ...calls(['c', 'agent_call', { function: 'no::such', description: 'Look', payload: {} }]), frames: [{ type: 'functioncall_start', partial: partial(call) }, { type: 'functioncall_delta', id: 'c', delta: '{"function":"no::', arguments_preview: { function: 'no::such' } }, { type: 'functioncall_delta', id: 'c', delta: 'such"' }] }, text('ok')]), seen = await watched(s);
    const { session_id } = await s.send({ message: 'Go' }); await s.end(session_id); const a = seen.map((c) => c[0]?.arguments).filter((x) => x?._partial).pop();
    same(a, { _partial: true, _streaming: '{"function":"no::such"', function: 'no::such' }, 'what is written: ' + JSON.stringify(seen)); return 'shown';
  },
}, 48010);
