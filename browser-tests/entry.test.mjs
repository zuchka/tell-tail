import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { chromium, monitorDesktop, monitorMcp } from './helpers.mjs';

async function launch(t, run, args) {
  const server = await run(args);
  t.after(() => server.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport: {width:360,height:800}});
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  return { server, page };
}

test('a passive collector exposes counts while waiting for tool activity, without raw log bodies', async t => {
  const dir = await mkdtemp(join(tmpdir(),'tt-passive-'));
  t.after(() => rm(dir, {recursive:true,force:true}));
  await writeFile(join(dir,'desktop.log'),'INFO PRIVATE_BODY\nERROR PRIVATE_ERROR\n');
  const {server,page} = await launch(t,monitorDesktop,['--source','codex-desktop','--log-dir',dir]);
  await page.goto(server.url);
  await page.locator('#name').getByText('Desktop logs').waitFor();
  await page.locator('#coverage').getByText(/Aggregate counts only/).waitFor();
  const snapshot = await fetch(server.url + 'api/monitor/browser', {headers:{'X-Tell-Tail-Monitor':'1'}});
  const data = await snapshot.json();
  assert.deepEqual(data.rows.map(r=>r.key), ['desktop']);
  assert.match(data.rows[0].context.join(' '), /Session · 2 records/);
  assert.doesNotMatch(JSON.stringify(data), /PRIVATE/);
  await page.getByRole('button',{name:'Sources',exact:true}).click();
  await page.getByRole('link',{name:'Desktop log counts'}).click();
  await page.locator('#total-records').getByText('2',{exact:true}).waitFor();
});

test('the MCP-only monitor includes live exported calls without inspection inputs', async t => {
  const {readFile} = await import('node:fs/promises');
  const {record,batch} = await import('./otlp-fixture.mjs');
  const dir = await mkdtemp(join(tmpdir(),'tt-mcp-monitor-'));
  t.after(() => rm(dir, {recursive:true,force:true}));
  const config = join(dir,'otel.toml'), key = join(dir,'key');
  const {server,page} = await launch(t,monitorMcp,[
    '--source','codex-desktop','--log-dir',dir,'--trace-port','0',
    '--trace-token-file',key,'--trace-config-out',config,
  ]);
  await page.goto(server.url);
  const endpoint = (await readFile(config,'utf8')).match(/endpoint = "([^"]+)"/)[1];
  const sent = await fetch(endpoint,{method:'POST',body:batch([record('PRIVATE_CALL','false')]),
    headers:{'Content-Type':'application/x-protobuf','X-Tell-Tail-Probe-Key':(await readFile(key,'utf8')).trim()}});
  assert.equal(sent.ok,true);
  await page.locator('#name').getByText('Codex').waitFor();
  await page.locator('#finding').getByText('1 failed').waitFor();
  await page.locator('#inspect').click();
  await page.locator('#facts').getByText('Reported failure').waitFor();
  await page.locator('#facts').getByText('123 ms · source reported').waitFor();
  assert.equal(await page.locator('#record-link').isVisible(),false);
  assert.equal(await page.locator('#reliability').isVisible(),false);
  await page.locator('#context summary').click();
  assert.equal(await page.locator('#tool-search').getAttribute('href'), '/mcp?view=traces');
  await page.getByLabel('Failures only').check();
  assert.equal(await page.locator('#problems').isVisible(), false);
  assert.doesNotMatch(await page.locator('body').textContent(),/PRIVATE/);
});

test('live searches open beside the frozen tool or server investigation', async t => {
  const {server,page} = await launch(t,monitorDesktop,['--demo']);
  await page.goto(server.url);
  async function search(link, destination) {
    const receipt = await page.locator('#when').innerText();
    const popup = page.waitForEvent('popup');
    await page.locator(link).click();
    const live = await popup;
    await live.locator(destination).waitFor({timeout:8000});
    await live.close();
    assert.equal(await page.locator('#state').innerText(),'Frozen');
    assert.equal(await page.locator('#when').innerText(),receipt);
  }
  await page.locator('#notes button').filter({hasText:'status'}).click();
  await page.locator('#facts').getByText('demo-deploy').waitFor();
  await page.locator('#facts').getByText('194 ms · source reported').waitFor();
  await page.locator('#context summary').click();
  assert.equal(await page.locator('#server-search').isVisible(),false);
  await search('#tool-search', '[data-view=tools][aria-current=page]');
  assert.equal(await page.locator('#problems').isVisible(),false);
  await page.getByLabel('Failures only').check();
  await search('#problems', '[data-view=problems][aria-current=page]');
  await page.locator('#back').click();
  await page.locator('.source').filter({hasText:'demo-calendar'}).click();
  await page.locator('#inspect').click();
  await page.locator('#context summary').click();
  assert.equal(await page.locator('#tool-search').isVisible(),false);
  assert.equal(await page.locator('#problems').isVisible(),false);
  await search('#server-search', '#timeline-tab[aria-selected=true]');
});

test('collector evidence links retain the selected revision and expose only supported investigations', async t => {
  const {server,page} = await launch(t,monitorDesktop,['--demo']);
  await page.goto(server.url);
  await page.locator('#inspect').click();
  const id = (await page.locator('#when').textContent()).match(/#(\d+)/)[1];
  const link = page.locator('#record-link');
  const pin = new URL(await link.getAttribute('href'),server.url).searchParams;
  assert.equal(pin.get('id'),id);
  assert.ok(pin.get('as_of') && pin.get('epoch'));
  const popup = page.waitForEvent('popup');
  await link.click();
  const full = await popup;
  await full.locator('#results').getByText(/Record /).first().waitFor();
  await full.close();
  assert.equal(await page.locator('#state').textContent(), 'Frozen');
  assert.ok((await page.locator('#when').textContent()).endsWith('#' + id));
  assert.doesNotMatch(await page.locator('nav').innerText(), /trace setup|Desktop log counts|doctor/i);
  await page.getByRole('button',{name:'Sources',exact:true}).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText(/Demo · synthetic logs/).waitFor();
  await dialog.getByText(/demo-calendar MCP/).waitFor();
  await dialog.getByText(/Codex · /).waitFor();
  assert.equal(await dialog.locator('a[data-mcp]').isVisible(),false);
  assert.ok(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth));
  await dialog.getByText('Coverage and trace setup').click();
  await page.locator('#capture-sources').getByRole('heading', {name:'Tool telemetry'}).waitFor();
});

test('MCP starts at server evidence and keeps the focused timeline reachable', async t => {
  const {server,page} = await launch(t,monitorMcp,['--demo']);
  await page.goto(server.url);
  await page.locator('#name').getByText(/MCP/).waitFor();
  assert.equal(await page.getByRole('button',{name:'More'}).count(),0);
  assert.equal(await page.getByRole('combobox',{name:'Time window'}).count(),0);
  assert.equal(await page.getByRole('link',{name:'Activity timeline'}).count(),0);
  assert.equal(await page.getByRole('button',{name:'Find activity'}).count(),0);
  assert.equal(await page.getByRole('link',{name:'MCP diagnostics'}).count(),1);
  await page.locator('#notes button').filter({hasText:'Failed'}).first().click();
  await page.locator('#facts').getByText(/reauthentication required/).waitFor();
  await page.locator('#facts').getByText(/Sign in to this server again/).waitFor();
  assert.equal(await page.locator('#record-link').isVisible(), false);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#back').click();
  await page.getByRole('button',{name:'Sources',exact:true}).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Tool results and trace setup').waitFor();
  await dialog.getByText('Disabled').waitFor();
  assert.equal(await dialog.locator('a[data-ai]:visible').count(),0);
  await page.keyboard.press('Escape');
  await page.locator('#diagnostics').click();
  await page.locator('#timeline-tab[aria-selected=true]').waitFor();
  assert.equal(new URL(page.url()).pathname,'/mcp');
  await page.goto(server.url + 'monitor?source=999');
  await page.locator('#missing').waitFor();
  await page.getByRole('link',{name:'MCP diagnostics'}).click();
  await page.locator('#timeline-tab[aria-selected=true]').waitFor();
  await page.goto(server.url);
  await page.getByRole('button',{name:'Sources',exact:true}).click();
  await dialog.getByText('Tool results and trace setup').click();
  await page.locator('#traces-tab[aria-selected=true]').waitFor();
});

test('Watch offers Find activity and the time selector even without a selected source', async t => {
  const {server,page} = await launch(t,monitorDesktop,['--demo']);
  for (const path of ['', 'monitor?source=999']) {
    await page.goto(server.url + path);
    if (path) await page.locator('#missing').waitFor();
    else await page.locator('#inspect').click();
    assert.equal(await page.getByRole('button',{name:'More',exact:true}).count(),0);
    const time = page.getByLabel('Time window',{exact:true});
    assert.equal(await time.inputValue(),'minute');
    if (!path) {
      const resume=page.getByRole('button',{name:'Go live'});
      assert.equal((await resume.boundingBox()).height,(await time.boundingBox()).height);
    }
    assert.deepEqual(await time.locator('option').allTextContents(),['Last 60s','Saved history','Unmatched imports']);
    assert.equal(await page.locator('nav a:visible').count(),0);
    await page.getByRole('button',{name:'Find activity'}).click();
    const link = page.getByRole('link',{name:'Full timeline (live, new tab)'});
    assert.equal(await link.getAttribute('href'),'/activity');
    assert.equal(await link.getAttribute('target'),'_blank');
    await page.locator('#find-back').click();
    assert.equal(await page.locator('#state').innerText(), 'Frozen');
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
});

test('an older frame without a collector revision keeps the live timeline available', async t => {
  const {server, page} = await launch(t, monitorDesktop, ['--demo']);
  const frame = await (await fetch(server.url + 'api/monitor/browser', {headers:{'X-Tell-Tail-Monitor':'1'}})).json();
  delete frame.activity;
  await page.route('**/api/monitor/browser', r => r.fulfill({json:frame}));
  await page.goto(server.url);
  await page.locator('#find-unavailable').waitFor();
  assert.equal(await page.locator('#find-open').isVisible(), false);
  assert.equal(await page.getByRole('link', {name:'Activity timeline'}).getAttribute('href'), '/activity');
});

test('the timeline reaches tools, problems, reliability and MCP diagnostics without a source at 360px', async t => {
  const dir = await mkdtemp(join(tmpdir(),'tt-empty-'));
  t.after(() => rm(dir, {recursive:true,force:true}));
  const {server,page:watch} = await launch(t,monitorDesktop,['--source','codex-desktop','--log-dir',dir]);
  await watch.goto(server.url + 'monitor?source=999');
  await watch.locator('#missing').waitFor();
  await watch.getByRole('button',{name:'Find activity'}).click();
  await watch.getByText('No retained activity yet.').waitFor();
  await watch.getByText('Tool telemetry · disabled').waitFor();
  // A popup can paint the navigation before the module installs its handlers.
  const ready = Promise.withResolvers();
  await watch.context().route('**/activity.mjs', async route => {
    await ready.promise;
    await route.continue();
  });
  const popup = watch.waitForEvent('popup');
  await watch.getByRole('link',{name:/Full timeline/}).click();
  const page = await popup;
  await page.setViewportSize({width:360,height:800});
  const problems = page.locator('[data-view=problems]');
  try {
    await problems.waitFor();
    assert.ok(await problems.isDisabled());
  } finally {
    ready.resolve();
  }
  assert.equal(await watch.locator('#state').innerText(), 'Frozen');
  for (const view of ['problems', 'tools']) {
    await page.locator('[data-view='+view+']').click();
    await page.locator('[data-view='+view+'][aria-current=page]').waitFor();
  }
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.getByRole('link',{name:'Reliability',exact:true}).click();
  await page.getByText(/No retained observations match/).waitFor();
  await page.getByRole('link',{name:'Tools & MCP'}).click();
  await page.getByRole('link',{name:'MCP diagnostics'}).click();
  await page.locator('#timeline-tab[aria-selected=true]').waitFor();
});

test('Sources reports missing access and keeps setup available if coverage fails', async t => {
  const dir = await mkdtemp(join(tmpdir(),'tt-absent-'));
  t.after(() => rm(dir, {recursive:true,force:true}));
  const {server,page} = await launch(t,monitorDesktop,['--source','codex-desktop','--log-dir',join(dir,'missing')]);
  const sources = page.getByRole('button',{name:'Sources',exact:true});
  const dialog = page.getByRole('dialog');
  const requests = [];
  page.on('request', r => requests.push(new URL(r.url()).pathname));
  await page.goto(server.url + 'monitor?source=999');
  await page.locator('#missing').waitFor();
  assert.ok(!requests.includes('/api/activity/sources'));
  await sources.click();
  await dialog.getByText(/waiting for directory/).waitFor();
  await dialog.getByText('0 files followed').waitFor();
  await dialog.getByText('Disabled').waitFor();
  await dialog.getByText('tell-tail doctor').waitFor();
  await page.keyboard.press('Escape');
  await page.route('**/api/activity/sources', r => r.fulfill({status:503}));
  await sources.click();
  await dialog.getByText('Coverage unavailable').nth(1).waitFor();
  assert.equal(await dialog.getByRole('link',{name:'Desktop log counts'}).getAttribute('href'),'/logs');
  await dialog.getByRole('button',{name:'Add log file'}).click();
  assert.equal(await dialog.locator('.readers').isVisible(),false);
  await dialog.getByRole('button',{name:'Cancel'}).click();
  await dialog.getByText('Coverage and trace setup').click();
  assert.equal(new URL(page.url()).search, '?view=sources');
});

test('saved activity investigation URLs still enter the chosen view', async t => {
  const {server,page} = await launch(t,monitorDesktop,['--demo']);
  for(const view of ['tools','problems','sources']) {
    await page.goto(server.url + '?view=' + view);
    await page.locator('[data-view='+view+'][aria-current=page]').waitFor();
  }
});
