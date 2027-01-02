// Workers of a mesh that ask one call after the other, and count what they get. Compose starts it as `load`.
//   load::go     { asks: [{ function, payload }], at_once }   begins
//                                                             "$n" in a payload is another number each time
//   load::halt   {}                                           lets each call end, and gives the tally
import { connect } from './wire.mjs';
let going = false, runs = [], tally, began, n = 0, done, unknown;
const tell = (ask, what, text, ms) => {
  const key = `${ask}\0${what}\0${text}`, row = tally.get(key) ?? { ask, what, said: text, count: 0, slowest: 0 };
  row.count++; row.slowest = Math.max(row.slowest, ms); tally.set(key, row);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function one(asks, from) {
  for (let i = from; going; i++) {
    const k = i % asks.length, { function: id, text } = asks[k], numbered = text.includes('$n'), mine = ++n;
    const payload = JSON.parse(text.replaceAll('"$n"', mine).replaceAll('$n', mine)), at = performance.now(), r = await me.call(id, payload, {}, 60000), ms = Math.round(performance.now() - at);
    if (numbered) ((r.error ? unknown : done)[k] ??= []).push(mine);
    if (r.error) { tell(k, 'refused', `${r.error.code}: ${r.error.message}`.slice(0, 400), ms); await sleep(50); } else tell(k, 'answer', JSON.stringify(r.result ?? null), ms);
  }
}
const me = await connect('load');
await me.serves({
  'load::go': ({ asks, at_once = 8 }) => { going = true; began = Date.now(); tally = new Map(); done = {}; unknown = {}; asks = asks.map((a) => ({ ...a, text: JSON.stringify(a.payload) })); runs = Array.from({ length: at_once }, (_, i) => one(asks, i)); return { ok: true }; },
  'load::halt': async () => { going = false; await Promise.all(runs); return { ms: Date.now() - began, rows: [...tally.values()], done, unknown }; },
});
