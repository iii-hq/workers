// What a wiki page holds asks no other site until the person taps: the real
// page in a real browser, no engine. Every request to another origin is
// answered here and counted, so nothing leaves the machine.
//   npx playwright install chromium && npm run test:browser

import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { after, before, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { INDEX_HTML } from '../src/lib/ui.mjs';

const WIKI = 'http://wiki.test';
const STRANGER = 'https://stranger.example';
const MERMAID = 'https://cdn.jsdelivr.net/npm/mermaid@11/dist/';
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
);
const mermaidFile = (name) => fileURLToPath(new URL(name, import.meta.resolve('mermaid')));

let browser;
before(async () => {
  browser = await chromium.launch();
});
after(() => browser?.close());

/** Opens a wiki page with this text. `asked` grows with each request for something the UI itself doesn't need. */
async function open(markdown) {
  const context = await browser.newContext();
  const asked = [];
  const refused = [];
  const api = {
    '': [{ id: 'demo', repo_name: 'acme/shop', page_count: 1 }],
    '/demo': { id: 'demo', repo_name: 'acme/shop' },
    '/demo/pages': [{ slug: 'overview', title: 'Overview', category: 'Guide' }],
    '/demo/pages/overview': { slug: 'overview', title: 'Overview', markdown },
    '/demo/ask': { answer: markdown },
  };
  await context.route('**/*', async (route) => {
    const url = new URL(route.request().url());
    if (url.href.startsWith(MERMAID)) {
      return route.fulfill({
        contentType: 'text/javascript',
        headers: { 'access-control-allow-origin': '*' },
        body: await readFile(mermaidFile(`./${url.href.slice(MERMAID.length)}`)),
      });
    }
    if (url.href.startsWith('https://fonts.googleapis.com/css2?family=Chivo+Mono:')) {
      return route.fulfill({
        contentType: 'text/css',
        body: "@font-face{font-family:'Chivo Mono';src:url(https://fonts.gstatic.com/s/chivomono/demo.woff2)}",
      });
    }
    if (url.href === 'https://fonts.gstatic.com/s/chivomono/demo.woff2') return route.fulfill({ status: 404 });
    if (url.origin !== WIKI) {
      asked.push(url.href);
      return route.fulfill({ contentType: 'image/png', body: PNG });
    }
    if (url.pathname === '/openwiki') return route.fulfill({ contentType: 'text/html', body: INDEX_HTML });
    if (url.pathname === '/openwiki/own.png') return route.fulfill({ contentType: 'image/png', body: PNG });
    const json = api[url.pathname.replace('/openwiki/api/wikis', '')];
    return json ? route.fulfill({ json }) : route.fulfill({ status: 404, json: {} });
  });
  const page = await context.newPage();
  page.on('console', (line) => {
    if (line.text().includes('Content Security Policy')) refused.push(line.text());
  });
  await page.goto(`${WIKI}/openwiki#/wiki/demo/page/overview`);
  await page.locator('#main .md').waitFor();
  return { page, asked, refused, close: () => context.close() };
}

/** Longer than a page takes to ask for its pictures. */
const settle = (page) => page.waitForTimeout(500);
const fence = (text) => `\`\`\`mermaid\n${text}\n\`\`\``;

const FORMS = {
  'an address': [`![shot](${STRANGER}/a.png?a=1&b=2)`, `${STRANGER}/a.png?a=1&b=2`],
  'no scheme': ['![shot](//stranger.example/a.png)', 'http://stranger.example/a.png'],
  'one slash': ['![shot](https:/stranger.example/a.png)', `${STRANGER}/a.png`],
  'an uppercase scheme': ['![shot](HTTPS://STRANGER.example/a.png)', `${STRANGER}/a.png`],
  'a title': [`![shot](${STRANGER}/a.png "acme.example")`, `${STRANGER}/a.png`],
  'the wiki, another port': ['![shot](http://wiki.test:8080/a.png)', 'http://wiki.test:8080/a.png'],
  'marks in the address': [`![shot](${STRANGER}/*a*/**b**.png)`, `${STRANGER}/*a*/**b**.png`],
  'a table': [`| a | b |\n|---|---|\n| ![shot](${STRANGER}/a.png) | x |`, `${STRANGER}/a.png`],
  'a link around it': [`[![shot](${STRANGER}/a.png)](https://acme.example/docs)`, `${STRANGER}/a.png`],
};

for (const [form, [markdown, address]] of Object.entries(FORMS)) {
  test(`a picture from another site is asked for once, after the tap: ${form}`, async () => {
    const { page, asked, close } = await open(markdown);
    await settle(page);
    assert.deepEqual(asked, []);
    const picture = page.locator('#main .picture');
    assert.equal(await picture.count(), 1);
    assert.equal(await picture.locator('b').textContent(), new URL(address).host);
    await picture.hover();
    await picture.focus();
    await settle(page);
    assert.deepEqual(asked, []);

    const opened = page.waitForEvent('popup');
    await page.keyboard.press('Enter');
    await (await opened).waitForLoadState();
    assert.deepEqual(asked, [address]);
    assert.equal(await page.locator('#main .picture').count(), 1);
    await close();
  });
}

test('the host in view is the one the browser reads', async () => {
  const { page, close } = await open(
    '![shot](https://acme.example@stranger.example/a.png) ![shot](https://acme.example.stranger.example/a.png)',
  );
  assert.deepEqual(await page.locator('#main .picture b').allTextContents(), [
    'stranger.example',
    'acme.example.stranger.example',
  ]);
  await close();
});

test('a link around a picture still goes where it went', async () => {
  const { page, asked, close } = await open(
    `[![build](${STRANGER}/a.png) status](https://acme.example/docs) and [![own](/openwiki/own.png)](https://acme.example/)`,
  );
  const link = page.locator('#main a[href="https://acme.example/docs"]');
  assert.equal(await link.textContent(), 'build status');
  assert.equal(await page.locator('#main a a').count(), 0);
  assert.equal(await page.locator('#main a[href="https://acme.example/"] img').count(), 1);
  await settle(page);
  assert.deepEqual(asked, []);
  await close();
});

test("the wiki's own pictures and data: show as before", async () => {
  const { page, asked, close } = await open(
    `![own](/openwiki/own.png) ![data](data:image/png;base64,${PNG.toString('base64')})`,
  );
  await page.waitForFunction(() => {
    const all = [...document.querySelectorAll('#main img')];
    return all.length === 2 && all.every((img) => img.naturalWidth === 1);
  });
  assert.equal(await page.locator('#main .picture').count(), 0);
  assert.deepEqual(asked, []);
  await close();
});

test('an answer holds its pictures back too', async () => {
  const { page, asked, close } = await open(`![shot](${STRANGER}/a.png)`);
  await page.locator('#ask-btn').click();
  await page.locator('.ask-input').fill('how?');
  await page.keyboard.press('Enter');
  await page.locator('.ask-answer .md').waitFor();
  await settle(page);
  assert.deepEqual(asked, []);
  assert.equal(await page.locator('.ask-answer .picture').count(), 1);
  await close();
});

const DIAGRAMS = {
  "a label's picture": `flowchart TD\n A["<img src='${STRANGER}/a.png'>"]`,
  "a node's picture": `flowchart TD\n A@{ img: "${STRANGER}/a.png", label: "x", w: 60, h: 60 }`,
  themeCSS: `%%{init: {"themeCSS": "rect{mask-image:url(${STRANGER}/a.png)} svg{background-image:url(${STRANGER}/b.png)}"}}%%\nflowchart TD\n A[x]`,
  "an actor's icon": `sequenceDiagram\n participant A\n properties A: {"icon": "${STRANGER}/a.png"}\n A->>A: x`,
  "a block's style": `block-beta\n a["x"]\n style a fill:url(${STRANGER}/a.png)`,
};

for (const [part, source] of Object.entries(DIAGRAMS)) {
  test(`a Mermaid diagram asks nobody: ${part}`, async () => {
    // The one after it is drawn, so the first one is over, drawn or not.
    const { page, asked, close } = await open(`${fence(source)}\n\n${fence('flowchart LR\n A --> B')}`);
    await page.locator('.mmout').last().locator('svg').waitFor();
    assert.equal(await page.locator('.mmout .spinner').count(), 0);
    await settle(page);
    assert.deepEqual(asked, []);
    await close();
  });
}

test('the page itself loads under its policy: the font, the diagrams, the API', async () => {
  const { page, asked, refused, close } = await open(
    [
      fence('flowchart LR\n A[Cart] --> B[Order]'),
      fence('sequenceDiagram\n Cart->>Order: checkout'),
      fence('classDiagram\n Cart <|-- Order'),
    ].join('\n\n'),
  );
  await page.waitForFunction(() => document.querySelectorAll('.mmout svg').length === 3);
  assert.equal(await page.evaluate(() => [...document.fonts].some((font) => font.family.includes('Chivo Mono'))), true);
  assert.deepEqual(refused, []);
  assert.deepEqual(asked, []);
  await close();
});
