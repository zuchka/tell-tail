import assert from 'node:assert/strict';
import {test} from 'node:test';
import {appendFile, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {chromium, monitorDesktop, root} from './helpers.mjs';

const records = await readFile(join(root, 'tests/fixtures/desktop-activity.log'), 'utf8');
async function launch(t, width, demo = false) {
  const dir = await mkdtemp(join(tmpdir(), 'tt-find-'));
  t.after(() => rm(dir, {recursive:true, force:true}));
  const file = join(dir, 'desktop.log');
  await writeFile(file, '');
  const server = await monitorDesktop(demo ? ['--demo'] : ['--source','codex-desktop','--log-dir',dir]);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width, height:800}});
  page.setDefaultTimeout(8000);
  const errors = [], requests = [];
  page.on('pageerror', err => errors.push(err.message));
  t.after(() => assert.deepEqual(errors, []));
  page.on('request', req => {
    if (req.url().includes('/api/activity/item')) requests.push(new URL(req.url()));
  });
  await page.goto(server.url);
  await page.locator('#find-open').waitFor();
  assert.equal(requests.length, 0);
  // Wait for the frame that includes the completed second of the last receipt.
  async function append(text, count) {
    await appendFile(file, text);
    const until = Date.now() + 8000;
    while (Date.now() < until) {
      const data = await (await fetch(server.url + 'api/activity/items?diagnostics=true')).json();
      if (data.matched >= count) {
        const last = data.items[0].received_ms;
        const response = await page.waitForResponse(r => r.url().endsWith('/api/monitor/browser'));
        if (Math.floor((await response.json()).at_ms / 1000) * 1000 > last) return;
      } else await new Promise(resolve => setTimeout(resolve, 30));
    }
    assert.fail('Collector did not finish the requested interval');
  }
  return {page, requests, append, server};
}

test('360 px · search a passive collector and return to the frozen minute during intake', async t => {
  const {page, requests, append} = await launch(t, 360);
  await append(records.split('\n').slice(0,3).join('\n') + '\n', 3);
  await page.locator('#find-open').click();
  await page.locator('#find-category').selectOption('connections');
  const closed = page.locator('.find-hit').filter({hasText:'ChatGPT transport closed'});
  await closed.click();
  const detail = page.locator('#find-detail');
  await detail.getByText(/not proof of failure/).waitFor();
  assert.match(await detail.innerText(), /App-wide/);
  assert.match(await detail.innerText(), /Received after collector startup/);
  assert.equal(await detail.locator('#find-strip .mark').count(), 30);
  assert.equal(await detail.locator('#find-strip .current').count(), 1);
  assert.equal(await detail.locator('#find-strip .failure').count(), 0);
  assert.equal(await detail.locator('#find-strip [title*="Incomplete coverage"]').count() > 0, true);
  assert.match(await detail.innerText(), /2026-11-19 .* UTC/);
  assert.doesNotMatch(await detail.innerText(), /PRIVATE/);
  assert.equal(await page.locator('#find-rail').isVisible(), false);
  const before = await detail.innerText();
  await append(records.split('\n')[0] + '\n', 4);
  assert.equal(await detail.innerText(), before);
  const retry = detail.locator('.find-nearby button').filter({hasText:'reconnect scheduled'});
  await retry.click();
  await detail.getByRole('heading', {name:'ChatGPT reconnect scheduled'}).waitFor();
  await page.locator('#find-back').getByText(/Previous/).click();
  await retry.waitFor();
  assert.ok(await retry.evaluate(el => el === document.activeElement));
  assert.equal(await detail.innerText(), before);
  await page.keyboard.press('Escape');
  assert.ok(await closed.evaluate(el => el === document.activeElement));
  assert.equal(await page.locator('.find-hit').count(), 3);
  assert.equal(new Set(requests.map(url => url.searchParams.get('as_of'))).size, 1);
  assert.ok(requests.every(url => url.searchParams.has('epoch') && !url.searchParams.has('input')));
  await page.locator('#find-back').click();
  assert.equal(await page.locator('#state').innerText(), 'Frozen');
  assert.equal(await page.locator('#name').innerText(), 'Desktop logs');
  await page.locator('#freeze').click();
  assert.equal(await page.locator('#state').innerText(), 'Live');
});

test('a recovered MCP run keeps the same witness and provenance in each reader', async t => {
  const {page, server, append} = await launch(t, 360);
  const line = (n,status,run) => `2026-12-07T10:42:0${n}Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status=${status} threadId=PRIVATE_${run} hostId=local\n`;
  await append(line(1,'failed','A') + line(2,'ready','B') + line(3,'ready','A'), 3);
  await page.locator('#notes button').filter({hasText:'Failed'}).first().click();
  const receipt = await page.locator('#facts').innerText();
  const [,failure,ready] = receipt.match(/Failure #(\d+) at .*\s+Ready #(\d+) at /);
  assert.match(receipt, /Recovered after 2s/);
  await page.keyboard.press('/');
  await page.locator(`.find-hit[data-id="${failure}"]`).click();
  const detail = page.locator('#find-detail');
  await detail.getByText(`Same run · failure #${failure} followed by Ready #${ready}`).waitFor();
  const reference = await detail.locator('details p').filter({hasText:/generation .* · byte/}).first().textContent();
  assert.doesNotMatch(await detail.textContent(), /PRIVATE_/);
  await page.goto(server.url + 'activity?view=problems');
  await page.locator(`.event-row[data-id="${failure}"]`).click();
  await page.locator('#detail-content').getByText('Failure group').waitFor();
  const recovery = page.locator('#detail-content dt').getByText('Recovery',{exact:true}).locator('+ dd');
  assert.equal(await recovery.textContent(), await page.evaluate(() =>
    new Date('2026-12-07T10:42:03Z').toLocaleString([], {hour12:false})));
  assert.ok((await page.locator('#detail-content').textContent()).includes(reference));
});

test('wide rail previews a result, resizes with the selection and restores Inspect', async t => {
  const {page} = await launch(t, 1024, true);
  await page.locator('#summary').getByText(/4 results/).waitFor();
  await page.locator('#notes button').filter({hasText:'status'}).click();
  const original = await page.locator('#when').innerText();
  await page.keyboard.press('/');
  await page.locator('#find-category').selectOption('tools');
  const deploy = page.locator('.find-hit').filter({hasText:'demo-deploy'});
  await deploy.click();
  await page.locator('#find-detail').getByText('194 ms · source reported').waitFor();
  const facts = await page.locator('#find-detail dl').innerText();
  assert.match(facts, /Result receipt\s+\d{4}-\d\d-\d\d .* UTC/);
  assert.doesNotMatch(facts, /Result received|tool-[a-f0-9]{32}/);
  assert.match(await page.locator('#find-detail details').textContent(), /Local scope · tool-/);
  assert.equal(await page.locator('#find-rail').isVisible(), true);
  await page.setViewportSize({width:320, height:740});
  await page.locator('#find-back').getByText(/Results/).waitFor();
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#find-back').click();
  assert.ok(await deploy.evaluate(el => el === document.activeElement));
  assert.ok(await page.locator('#find-category').evaluate(el => el.offsetWidth > 105
    && el.offsetTop === document.querySelector('#find-range').offsetTop));
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#when').innerText(), original);
  assert.equal(await page.locator('#state').innerText(), 'Frozen');
});

test('Inspect, Find and the timeline agree on failed and unknown tool verdicts', async t => {
  const {page, server} = await launch(t, 1024, true);
  const timeline = await page.context().browser().newPage();
  timeline.setDefaultTimeout(8000);
  const privateReads = [];
  for (const p of [page,timeline]) p.on('request', r => {
    const url = new URL(r.url());
    if (url.searchParams.has('input') || url.pathname.endsWith('/turn')) privateReads.push(url.href);
  });
  await timeline.goto(server.url + 'activity');
  await page.locator('#summary').getByText(/4 results/).waitFor();
  const fields = async target => {
    await target.locator('dt').first().waitFor();
    return target.locator('dt').evaluateAll(nodes => Object.fromEntries(
      nodes.map(n => [n.textContent,n.nextElementSibling.textContent])));
  };
  for (const [tool, execution] of [['status','Reported failure'], ['list','Unknown']]) {
    await page.locator('#notes button').filter({hasText:tool}).click();
    const id = (await page.locator('#when').innerText()).match(/#(\d+)$/)[1];
    const watch = await fields(page.locator('#facts'));
    assert.equal(watch.Execution, execution);
    await page.keyboard.press('/');
    await page.locator('#find-category').selectOption('tools');
    await page.locator(`.find-hit[data-id="${id}"]`).click();
    const find = await fields(page.locator('#find-detail'));
    await timeline.locator(`.event-row[data-id="${id}"]`).click();
    const detail = await fields(timeline.locator('#detail-content'));
    for (const key of ['Source', 'Scope', 'Origin', 'Source time']) assert.equal(detail[key], find[key], key);
    for (const [key, value] of Object.entries(watch)) {
      // Inspect omits the date on the frozen minute.
      assert.ok(find[key].endsWith(value), key);
      assert.equal(detail[key], find[key], key);
    }
    await timeline.keyboard.press('Escape');
    await page.keyboard.press('Escape');
    await page.locator('#back').click();
  }
  assert.deepEqual(privateReads, []);
});

test('widening after a narrow page change previews a result from the visible page', async t => {
  const {page} = await launch(t, 360, true);
  await page.locator('#summary').getByText(/4 results/).waitFor();
  await page.locator('#find-open').click();
  await page.locator('.find-hit').filter({hasText:'demo-deploy'}).click();
  await page.locator('#find-detail h1').getByText(/demo-deploy/).waitFor();
  await page.locator('#find-back').click();
  await page.locator('#find-older').click();
  const first = page.locator('.find-hit').first();
  const id = await first.getAttribute('data-id');
  await page.setViewportSize({width:1024, height:740});
  await page.locator('#find-detail').waitFor();
  assert.equal(await first.getAttribute('aria-pressed'), 'true');
  await page.locator('#find-detail dl').waitFor();
  assert.ok((await page.locator('#find-detail > p').first().textContent()).includes('#' + id + ' ·'));
});

test('an older result needs explicit expansion and stays outside the frozen minute', async t => {
  const {page, server, requests} = await launch(t, 360, true);
  // Advance the screen clock without waiting five minutes or changing the store.
  const frame = await (await fetch(server.url + 'api/monitor/browser', {headers:{'X-Tell-Tail-Monitor':'1'}})).json();
  frame.at_ms += 300000;
  frame.rows = [];
  await page.route('**/api/monitor/browser', route => route.fulfill({json:frame}));
  await page.goto(server.url + 'monitor?source=999');
  await page.locator('#find-open').click();
  const query = page.locator('#find-query');
  await query.fill('demo-deploy');
  await page.locator('#find-category').selectOption('tools');
  await page.getByRole('button', {name:'Search all retained'}).click();
  await page.locator('.find-hit').click();
  await page.locator('#find-outside').waitFor();
  assert.equal(await page.locator('#find-strip').count(), 0);
  assert.equal(await query.inputValue(), 'demo-deploy');
  assert.equal(await page.locator('#find-category').inputValue(), 'tools');
  assert.equal(await page.locator('#find-range').inputValue(), 'retained');
  assert.ok(requests.some(u => u.searchParams.get('q') === 'demo-deploy' && !u.searchParams.has('since')));
  assert.ok(!page.url().includes('demo-deploy'));
  assert.doesNotMatch(await page.evaluate(() => JSON.stringify([localStorage,sessionStorage])), /demo-deploy/);
  await page.locator('#find-back').click();
  await page.locator('#find-back').click();
  assert.equal(await query.inputValue(), '');
  assert.ok(await page.locator('#missing').isVisible());
  assert.equal(await page.locator('#state').innerText(), 'Frozen');
});

test('diagnostics, stale responses and expiry stay scoped to the search', async t => {
  const {page, append} = await launch(t, 360);
  await append(records, 14);
  await page.locator('#find-open').click();
  await page.locator('#find-hidden').getByText(/2 hidden/).waitFor();
  await page.locator('#find-diagnostics').check();
  const query = page.locator('#find-query');
  await query.fill('routed');
  await page.locator('.find-hit').getByText(/routed/i).first().waitFor();
  let unblock;
  const held = new Promise(resolve => { unblock = resolve; });
  await page.route('**/api/activity/items?*', async route => {
    if (new URL(route.request().url()).searchParams.get('q') === 'slow') await held;
    await route.continue().catch(() => {});
  });
  const slow = page.waitForRequest(r => r.url().includes('q=slow'));
  await query.fill('slow');
  await slow;
  await query.fill('transport closed');
  await page.locator('.find-hit').getByText(/transport closed/).waitFor();
  unblock();
  await page.route('**/api/activity/item/*', route => route.fulfill({status:410}));
  await query.press('Enter');
  await page.getByText('This snapshot expired').waitFor();
  assert.equal(await page.locator('.find-hit').count(), 0);
  assert.equal(await page.locator('#find-detail').textContent(), '');
  assert.ok(await page.getByRole('link', {name:/Full timeline/}).isVisible());
  await page.locator('#freeze').click();
  assert.equal(await page.locator('#state').innerText(), 'Live');
});

test('rail pages cross API cursors without gaps, and filtering starts from the entire snapshot', async t => {
  const {page, append, requests} = await launch(t, 360);
  const [opened, closed] = records.split('\n');
  await append(closed + '\n' + (opened + '\n').repeat(115), 116);
  await page.locator('#find-open').click();
  const hits = page.locator('.find-hit');
  const seen = [];
  for (let n = 0; n < 28; ++n) {
    await hits.first().waitFor();
    seen.push(...await hits.evaluateAll(rows => rows.map(row => row.dataset.id)));
    if (await page.locator('#find-older').isDisabled()) break;
    await page.locator('#find-older').click();
  }
  assert.equal(seen.length, 116);
  assert.equal(new Set(seen).size, 116);
  assert.ok(requests.some(u => u.searchParams.has('cursor')));
  await hits.last().click();
  const counts = await page.locator('#find-strip').getAttribute('aria-label');
  assert.equal([...counts.matchAll(/(\d+) matches/g)].reduce((sum, m) => sum + Number(m[1]), 0), 116);
  await page.locator('.find-nearby button').first().click();
  await page.locator('#find-detail h1').getByText(/opened/).waitFor();
  await page.locator('#find-back').click();
  await page.locator('#find-detail h1').getByText(/closed/).waitFor();
  await page.locator('#find-back').click();
  const last = await page.locator('#find-position').innerText();
  await page.locator('#find-newer').click();
  await page.locator('#find-older').click();
  assert.equal(await page.locator('#find-position').innerText(), last);
  await page.locator('#find-query').fill('transport closed');
  await page.locator('#find-position').getByText('1–1 of 1').waitFor();
  assert.ok(await page.locator('#find-newer').isDisabled());
  assert.equal(await hits.getAttribute('data-id'), seen.at(-1));
});

test('a restart invalidates the held evidence even when the next collector reuses IDs', async t => {
  const {page, server} = await launch(t, 1024, true);
  await page.locator('#summary').getByText(/4 results/).waitFor();
  await page.locator('#find-open').click();
  await page.locator('#find-detail dl').waitFor();
  const frame = await (await fetch(server.url + 'api/monitor/browser', {headers:{'X-Tell-Tail-Monitor':'1'}})).json();
  frame.epoch = 'restarted';
  frame.activity.as_of = '0';
  await page.route('**/api/monitor/browser', route => route.fulfill({json:frame}));
  await page.getByText('This snapshot expired').waitFor();
  assert.equal(await page.locator('#find-detail').textContent(), '');
  assert.equal(await page.locator('.find-hit').count(), 0);
  assert.ok(await page.locator('#find-query').isDisabled());
  await page.locator('#find-back').click();
  assert.equal(await page.locator('#state').innerText(), 'Frozen');
});

test('Watch search rejects unpinned clocks, mixed datasets and private input requests', async t => {
  const {server} = await launch(t, 1024, true);
  const frame = await (await fetch(server.url + 'api/monitor/browser', {headers:{'X-Tell-Tail-Monitor':'1'}})).json();
  const pin = new URLSearchParams({watch_at:frame.at_ms, epoch:frame.epoch, as_of:frame.activity.as_of});
  const status = async path => (await fetch(server.url + 'api/activity/' + path)).status;
  assert.equal(await status('items?watch_at=' + frame.at_ms), 400);
  assert.equal(await status('items?' + pin + '&since=1&until=2'), 400);
  assert.equal(await status('bins?' + pin), 400);
  for (const parameter of ['input=1','dataset=saved','floor=0','cursor=other']) {
    assert.equal(await status('item/1?' + pin + '&' + parameter), 400);
  }
});
