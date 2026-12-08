// Run after cargo build --locked and npm ci --prefix browser-tests.
// node browser-tests/capture-docs.mjs [output directory]
// Exercise the actual embedded dashboards, with throwaway sources and no desktop configuration.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { chromium, monitor, monitorDesktop, monitorMcp, openIncident, root } from './helpers.mjs';
import { attr, batch } from './otlp-fixture.mjs';

const output = resolve(process.argv[2] || 'work/docs');
const home = await mkdtemp(join(tmpdir(), 'tell-tail-docs-'));
const logs = join(home, 'logs');
await mkdir(logs);
await mkdir(output, { recursive: true });
const browser = await chromium.launch();
Object.assign(process.env, {
  HOME: home, CODEX_HOME: join(home, '.codex'), XDG_CONFIG_HOME: home, XDG_DATA_HOME: home,
  TELL_TAIL_HISTORY_DIR: join(home, 'history'),
});
const cli = (...args) => execFileSync(resolve(root, process.env.TELL_TAIL_BIN || 'target/debug/tell-tail'), args, { encoding: 'utf8' });
const fixture = path => readFile(join(root, 'tests/fixtures', path), 'utf8');
const desktop = ['--source', 'codex-desktop', '--log-dir', logs];
const all = 'activity/reliability?range=all';
async function capture(server, route, visit, width = 1120, height = 940) {
  const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 2,
    colorScheme: 'light', reducedMotion: 'reduce', locale: 'en-US', timezoneId: 'UTC' });
  page.setDefaultTimeout(9000);
  const shot = async (name, selector, maxHeight) => {
    const area = selector ? page.locator(selector).first() : page;
    if (selector) await area.waitFor();
    await page.mouse.move(0, 0);
    await page.evaluate(() => document.fonts.ready);
    assert.doesNotMatch(await page.locator('body').innerText(), /PRIVATE_|\/Users\/|x-tell-tail-probe-key/);
    const options = { path: join(output, name + '.png'), animations: 'disabled' };
    if (maxHeight) {
      const box = selector ? await area.boundingBox() : { x: 0, y: 0, ...page.viewportSize() };
      await page.screenshot({ ...options, clip: { ...box, height: Math.min(maxHeight, box.height) } });
    } else await area.screenshot(options);
    console.log(name);
  };
  try {
    if (route !== null) await page.goto(server.url + route);
    await visit(page, shot, server.url);
  } finally {
    await page.close();
    await server.close();
  }
}

// Use the same minute as the terminal layout tests so every caption can
// refer to the same receipts, independent of machine speed and wall time.
async function watch() {
  const frame = JSON.parse(await fixture('monitor/browser.json'));
  for (const size of [1, 4]) {
    const server = size === 1 ? await monitor() : await monitorDesktop(['--demo']);
    await capture(server, null, async (p, shot, url) => {
      let seq = 0, rows = frame.rows.slice(0, size);
      // Only the mixed example has a collector. Use its actual snapshot pin.
      const activity = size === 4 ? frame.activity : undefined;
      await p.route('**/api/monitor/browser', r => r.fulfill({
        json: { ...frame, activity, rows, sequence: String(++seq) },
      }));
      await p.goto(url);
      await p.locator('#name').getByText('api.log').waitFor();
      assert.equal(await p.locator('.source').count(), size === 1 ? 0 : size);
      // Include the complete source controls even when the evidence changes height.
      const monitorShot = async (name, suffix = size) => {
        await p.evaluate(() => window.scrollTo(0, 0));
        assert.ok(await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
        const bottom = await p.getByRole('navigation', { name: 'Monitor options' })
          .evaluate(nav => Math.ceil(nav.getBoundingClientRect().bottom));
        assert.ok(bottom > 0 && bottom <= p.viewportSize().height);
        await shot(name + '-' + suffix, null, bottom);
      };
      await monitorShot('watch');
      await p.locator('#inspect').click();
      await p.locator('#preview').waitFor();
      if (size === 1) await p.getByText('Measurements and parsing', {exact:true}).click();
      await monitorShot('inspect');
      await p.locator('#back').click();
      await p.setViewportSize({ width: 360, height: 1100 });
      await monitorShot('narrow');
      if (size === 4) {
        await p.locator('.source').filter({hasText:'Codex'}).click();
        await p.locator('#strip .failure').click();
        await p.getByLabel('Event sources').selectOption('all');
        await p.locator('#facts').getByText('Exit 1').waitFor();
        await p.locator('#nearby-events').getByText(/req-608/).first().waitFor();
        await monitorShot('inspect', 'tool');
        await p.locator('#back').click();
        await p.setViewportSize({width:1120,height:1100});
        await p.locator('.source').filter({hasText:'docs MCP'}).click();
        await p.locator('#strip .failure').click();
        await p.locator('#facts').getByText('Recovered after 18s').waitFor();
        await monitorShot('inspect', 'server');
      } else {
        // Match standalone reader keys without publishing a developer's paths.
        rows = frame.rows.slice(0, 2).map((row, i) => ({
          ...row, key: i ? 'managed:1' : 'primary', context: ['/project/' + row.label, ...row.context.slice(1)],
        }));
        await p.route('**/api/log-sources', r => r.fulfill({json:{
          persistent:false, limit:16, sources:[{id:1, enabled:true, state:'following',
            config:{name:rows[1].label, path:rows[1].context[0]}}],
        }}));
        await p.setViewportSize({width:960,height:800});
        await p.locator('#freeze').click();
        await p.locator('#rail').getByText('worker.log').waitFor();
        await p.getByRole('button', {name:'Sources',exact:true}).click();
        await p.getByRole('button', {name:'Pause source'}).waitFor();
        await shot('file-controls', '.log-source-dialog');
      }
    });
  }
}

async function find() {
  async function captureFind(p, shot, name) {
    await p.locator('#find-detail dl').waitFor();
    await p.evaluate(() => { document.activeElement.blur(); window.scrollTo(0, 0); });
    const bottom = await p.locator('nav').evaluate(nav => Math.ceil(nav.getBoundingClientRect().bottom));
    assert.ok(bottom <= p.viewportSize().height);
    assert.ok(await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await shot(name, null, bottom);
  }
  await capture(await monitorDesktop(['--demo']), '', async (p, shot) => {
    await p.locator('#summary').getByText(/4 results/).waitFor();
    await p.locator('#find-open').click();
    await p.locator('.find-hit').filter({hasText:'demo-deploy'}).click();
    await p.locator('#find-detail').getByText('194 ms · source reported').waitFor();
    await captureFind(p, shot, 'failed-call');
  }, 1024, 1200);

  const dir = join(home, 'find'), file = join(dir, 'desktop.log');
  await mkdir(dir);
  await writeFile(file, '');
  await capture(await monitorDesktop(['--source','codex-desktop','--log-dir',dir]), '', async (p, shot) => {
    await p.locator('#find-open').waitFor();
    const lines = (await fixture('desktop-activity.log')).split('\n').slice(0,3);
    await appendFile(file, lines.map((line, i) =>
      line.replace(/^\S+/, new Date(Date.now() - 1200 + i * 500).toISOString())).join('\n') + '\n');
    // Wait for Watch itself to publish the completed receipt interval.
    await p.waitForResponse(async response => {
      if (!response.url().endsWith('/api/monitor/browser')) return false;
      const frame = await response.json();
      const {items, as_of} = await (await fetch(new URL('/api/activity/items', response.url()))).json();
      return items.length === 3 && frame.activity.as_of === as_of
        && Math.floor(frame.at_ms / 1000) * 1000 > items[0].received_ms;
    });
    await p.locator('#find-open').click();
    await p.locator('#find-category').selectOption('connections');
    await p.locator('.find-hit').filter({hasText:'transport closed'}).click();
    await p.locator('.find-nearby').waitFor();
    await captureFind(p, shot, 'search');
  }, 360, 1100);
}

async function activity() {
  await capture(await monitorDesktop(['--demo']), 'activity', async (p, shot) => {
    const failed = p.locator('.event-row').filter({ hasText: 'demo-deploy' }).first();
    await failed.waitFor();
    await shot('activity', null, 527);
    await p.locator('#pause').click();
    await p.locator('#search').fill('demo-deploy');
    await p.waitForFunction(() => document.querySelectorAll('.event-row').length === 1);
    await failed.click();
    await p.locator('#detail-title').filter({ hasText: 'demo-deploy' }).waitFor();
    await p.keyboard.press('Escape');
    await p.locator('[data-view="sources"]').click();
    await p.getByText(/Local call inspection is off/).first().waitFor();
    await shot('sources', '.source-section:has-text("Desktop logs and MCP diagnostics")');
    await shot('telemetry', '.source-section:has(h3:text-is("Tool telemetry"))');
    await p.locator('#user-sources').getByRole('button', { name: 'Manage sources' }).click();
    const dialog = p.locator('.log-source-dialog');
    await dialog.getByRole('button', { name: 'Add log file' }).click();
    await dialog.getByLabel('Name', { exact: true }).fill('API server');
    await dialog.getByLabel('Local file path').fill('/var/log/api.log');
    await dialog.getByLabel('Read from').selectOption('start');
    await shot('add-log', '.log-source-dialog');
  });
}

async function inspection() {
  const key = join(home, 'key'), config = join(home, 'otel.toml'), index = join(home, 'index.jsonl');
  const chat = '01900000-0000-7000-b000-000000000001';
  await writeFile(index, JSON.stringify({ id: chat, thread_name: 'Fix failing tests' }));
  await mkdir(join(home, 'archived_sessions'));
  const event = item => ({ type: 'event_msg', payload: { type: 'item_completed', thread_id: chat, turn_id: 'demo', item } });
  const records = [
    { type: 'session_meta', payload: { id: chat } },
    event({ type: 'UserMessage', content: [{ type: 'text', text: 'Why did cargo test exit early?' }] }),
    { type: 'response_item', payload: { type: 'custom_tool_call', call_id: 'wrapper', name: 'exec',
      internal_chat_message_metadata_passthrough: { turn_id: 'demo' } } },
    event({ type: 'CommandExecution', source: 'unified_exec_startup', id: 'shell',
      command: ['sh', '-c', 'cargo test --lib'], exit_code: 101, status: 'failed',
      aggregated_output: 'test parse_request ... FAILED\nassertion failed: response.is_ok()' }),
    { type: 'response_item', payload: { type: 'custom_tool_call_output', call_id: 'wrapper',
      internal_chat_message_metadata_passthrough: { turn_id: 'demo', executed_tool_calls: [{ name: 'functions.exec_command' }], tool_calls_complete: true } } },
  ];
  await writeFile(join(home, 'archived_sessions', 'rollout-test-' + chat + '.jsonl'), records.map(r => JSON.stringify(r)).join('\n'));
  const server = await monitorDesktop([...desktop, '--trace-port', '0', '--trace-token-file', key,
    '--trace-config-out', config, '--inspect-chat-index', index]);
  await capture(server, 'activity', async (p, shot) => {
    const endpoint = (await readFile(config, 'utf8')).match(/endpoint = "([^"]+)"/)[1];
    const make = fields => Buffer.concat(Object.entries({ 'event.name': 'codex.tool_result', 'conversation.id': chat,
      tool_namespace: 'functions', success: 'true', ...fields }).map(([k, v]) => attr(k, v)));
    const result = await fetch(endpoint, { method: 'POST', headers: { 'content-type': 'application/x-protobuf',
      'x-tell-tail-probe-key': (await readFile(key, 'utf8')).trim() }, body: batch([
      make({ call_id: 'wrapper', tool_name: 'exec' }),
      make({ call_id: 'shell', tool_name: 'exec_command', arguments: '{"cmd":"cargo test --lib"}',
        output: 'Chunk ID: abc\nWall time: 0.1 seconds\nProcess exited with code 101\nOutput:\ntest parse_request ... FAILED' }),
    ]) });
    assert.equal(result.status, 200);
    await p.locator('.event-row').filter({ hasText: 'Exit 101' }).click();
    await p.getByText('Show shell command', { exact: true }).click();
    await p.locator('#inspector details[open]').getByText('cargo test --lib', { exact: true }).waitFor();
    await p.locator('.turn-panel').getByText(/Exit 101/).filter({visible:true}).waitFor();
    const bottom = await p.getByRole('button', {name:'Show calls in this chat'}).evaluate(button =>
      button.getBoundingClientRect().bottom - button.closest('#inspector').getBoundingClientRect().top);
    await shot('command', '#inspector', Math.ceil(bottom) + 12);
    await p.keyboard.press('Escape');
    await p.locator('.event-row').filter({ hasText: 'functions.exec' }).filter({ hasNotText: 'Exit 101' }).first().click();
    await p.getByText('Why did cargo test exit early?', { exact: true }).waitFor();
    await p.locator('.turn-panel').getByText('Failure output').first().click();
    await shot('turn', '.turn-panel');
    await p.keyboard.press('Escape');
    const received = '.source-section:has(h3:text-is("Tool telemetry"))';
    await p.waitForFunction(async () => (await (await fetch('/api/activity/sources')).json()).sources.trace.status === 'receiving');
    await p.reload();
    await p.locator('[data-view="sources"]').click();
    await p.locator(received).getByText('Receiving telemetry', { exact: true }).waitFor();
    cli('doctor', '--json', '--web-port', new URL(server.url).port, '--trace-port', new URL(endpoint).port,
      '--require', 'receiver', '--require', 'tool-results');
    await shot('receiving', received);
  }, 1260, 1230);
}

async function mcp() {
  await capture(await monitorMcp(['--demo']), 'mcp', async (p, shot) => {
    await p.locator('#timeline tr').first().waitFor();
    await shot('mcp-timeline', null, 731);
    await p.locator('#issues-tab').click();
    await p.locator('#issues button').first().click();
    await p.locator('#detail-advice').filter({ hasText: /Sign in/ }).waitFor();
    await shot('mcp-issue', '#detail');
  });
  const line = (second, status, scope) => '2026-11-19T12:00:0' + second +
    'Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status=' + status + ' threadId=' + scope + ' hostId=local\n';
  await writeFile(join(logs, 'desktop.log'), line(1, 'failed', 'A') + line(2, 'ready', 'B') + line(3, 'ready', 'A'));
  await capture(await monitorDesktop(desktop), all + '&by=mcp', async (p, shot) => {
    await p.locator('td > a[data-metric=recovered]').click();
    await p.getByRole('link', { name: /^Ready record/ }).waitFor();
    await shot('recovery', '#results');
  });
}

async function review() {
  await capture(await monitorDesktop(['--demo']), '', async (p, shot) => {
    await p.locator('#notes button').filter({hasText:'status'}).click();
    await p.locator('#reliability > summary').click();
    await p.getByLabel('Reliability group').selectOption('execution');
    await p.locator('[data-metric=reported_failure]').click();
    await p.locator('#members tbody').getByText('status',{exact:true}).waitFor();
    await p.getByText(/Export covers all 4 records/).waitFor();
    await shot('inspect-count', '#reliability');
    await p.setViewportSize({width:360,height:900});
    await p.getByRole('button',{name:'Preview incident export'}).click();
    await p.getByRole('button',{name:'Save selected incident'}).waitFor();
    assert.ok(await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await shot('inspect-export','.save-incident');
  });
}

async function investigations() {
  const fn = join(home, 'calls.ndjson');
  await writeFile(fn, await fixture('tool-trace/reliability.ndjson'));
  const file = join(home, 'incident.json');
  await capture(await monitorDesktop(['--trace-replay', fn]), all, async (p, shot) => {
    await p.locator('[data-metric=p95]').waitFor();
    await shot('reliability', '#results');
    await p.locator('[data-metric=p95]').click();
    await p.getByText(/Nearest rank 3 of 3/).waitFor();
    await shot('percentile', '#results');
    await p.goBack();
    await p.getByRole('link', { name: 'Investigate' }).click();
    await p.getByRole('heading', { name: 'Highlights' }).waitFor();
    await shot('highlights', '#results', 275);
    await p.getByRole('button', { name: 'Preview incident export' }).click();
    await p.getByText(/Omits prompts/).waitFor();
    await shot('export', '#results section:has(button)');
    const download = p.waitForEvent('download');
    await p.getByRole('button', { name: 'Save selected incident' }).click();
    await (await download).saveAs(file);
  });
  await rm(fn);
  await capture(await openIncident(file), '', async (p, shot) => {
    await p.locator('[data-metric=p95]').waitFor();
    await shot('offline', 'main', 585);
  });
}

async function history() {
  const env = {...process.env, TELL_TAIL_HISTORY_DIR:join(home,'saved-examples')};
  const run = (...args) => execFileSync(resolve(root, process.env.TELL_TAIL_BIN || 'target/debug/tell-tail'), args, {env,encoding:'utf8'});
  const file = join(home, 'rollout.jsonl');
  await writeFile(file, await fixture('codex-rollout/exec-0.171.jsonl'));
  run('history', 'enable', '--days', '7', '--mib', '100');
  const project = JSON.parse(run('history', 'workspace', '--path', '/PRIVATE/worktree', '--alias', 'backend')).id;
  const args = ['history', 'import', '--format', 'codex-rollout', '--file', file];
  run(...args, '--dry-run');
  run(...args, '--apply');
  run('history','import','--file',join(root,'tests/fixtures/tool-trace/reliability.ndjson'),'--apply');
  run('history','disable');
  await capture(await monitorDesktop(desktop,env), '', async (p, shot, url) => {
    const time = p.getByLabel('Time window',{exact:true});
    async function savedShot(name) {
      await p.getByText(/Capture disabled · 7 days · 100 MiB/).waitFor();
      assert.ok(await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      const bottom = await p.locator('#history-panel').evaluate(el => Math.ceil(el.getBoundingClientRect().bottom));
      assert.ok(bottom <= p.viewportSize().height);
      await shot(name,null,bottom);
    }
    await time.selectOption('saved');
    await p.locator('.archive-rail button').filter({hasText:'docs.search'}).click();
    await p.locator('.archive-focus [data-metric=calls]').getByText('4',{exact:true}).waitFor();
    await savedShot('saved-groups');
    await p.setViewportSize({width:360,height:940});
    await time.selectOption('unmatched');
    await p.getByRole('button',{name:'Uncorrelated observations, 1'}).waitFor();
    await savedShot('unmatched');
    await p.setViewportSize({width:1120,height:940});
    await p.goto(url + all + '&dataset=saved&client=codex_cli&project=' + project);
    await p.locator('td > a[data-metric=calls]').waitFor();
    await p.getByText(/Capture disabled · 7 days · 100 MiB · Showing committed evidence/).waitFor();
    await shot('history', 'main', 678);
    await p.locator('td > a[data-metric=calls]').click();
    await p.getByRole('link', { name: /^Record / }).first().click();
    await p.getByText('Byte offset', { exact: true }).waitFor();
    await shot('offsets', '#results table');
  });
}

async function stream() {
  await capture(await monitor(['--demo', '--window', '5']), 'logs', async (p, shot) => {
    await p.getByText(/demo \(synthetic/).first().waitFor();
    await p.waitForTimeout(3300);
    await shot('log-source', '.source-panel');
    await p.waitForFunction(() => document.querySelector('#recent-errors')?.innerText.trim().length > 10, null, { timeout: 30000 });
    await p.waitForTimeout(5500);
    await p.getByRole('button', { name: 'Freeze display' }).click();
    await shot('rolling', 'section:has(> .metrics-grid)');
    await shot('charts', '.chart-panel');
    await p.locator('.recent-panel').evaluate(el => el.scrollIntoView());
    await shot('errors', '.recent-panel', 408);
    await p.locator('#parsing-help summary').click();
    await shot('coverage', '.parsing-note');
    await p.locator('.diagnostics summary').click();
    await shot('diagnostics', '.diagnostics');
    await p.getByRole('button', { name: 'Resume display' }).click();
    await p.waitForFunction(() => document.querySelector('#error-ratio').innerText === '0%' &&
      parseFloat(document.querySelector('#record-rate').innerText) > 50, null, { timeout: 20000 });
    await shot('healthy', 'section:has(> .metrics-grid)');
  });
}

try {
  const tasks = { watch, find, review, activity, inspection, investigations, history, mcp, stream };
  const selected = process.env.CAPTURE?.split(',') || Object.keys(tasks);
  const results = await Promise.allSettled(selected.map(name => tasks[name]()));
  for (const result of results) if (result.status === 'rejected') { console.error(result.reason); process.exitCode = 1; }
} finally {
  await browser.close();
  await rm(home, { recursive: true, force: true });
}
