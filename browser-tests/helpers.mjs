import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { resolve } from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const modulePath = process.env.PLAYWRIGHT_MODULE_DIR
  ? pathToFileURL(resolve(process.env.PLAYWRIGHT_MODULE_DIR, 'index.mjs')).href : 'playwright';
export const { chromium } = await import(modulePath);
export const root = fileURLToPath(new URL('..', import.meta.url));

export async function openCharts(page) {
  await page.locator('#inspect').click();
  const summary = page.getByText('Measurements and parsing', {exact:true});
  await summary.waitFor();
  if (!await page.locator('#context').evaluate(el => el.open)) await summary.click();
  const tab = page.waitForEvent('popup');
  await page.getByRole('link', {name:/Live charts and exact totals/}).click();
  return tab;
}

export async function monitor(args = []) {
  return start(['--output', 'web', ...args]);
}
export async function monitorMcp(args = []) {
  return start(['mcp', '--output', 'web', ...args]);
}
export async function monitorDesktop(args = [], env = process.env) {
  return start(['ai', '--output', 'web', ...args],env);
}
export async function openIncident(file,env=process.env) {
  return start(['incident','open','--no-open',file],env);
}
async function start(args,env=process.env) {
  const child = spawn(resolve(root, process.env.TELL_TAIL_BIN || 'target/debug/tell-tail'), args, { cwd: root, env, stdio: ['pipe', 'pipe', 'pipe'] });
  let diagnostic = '';
  let stdout = '';
  child.stdout.on('data', data => { stdout = (stdout + data).slice(-16384); });
  child.stdin.on('error', () => {});
  const url = await new Promise((accept, reject) => {
    const timer = setTimeout(() => { child.kill('SIGKILL'); reject(new Error(`Server startup timed out: ${diagnostic}`)); }, 10000);
    child.once('error', error => { clearTimeout(timer); reject(error); });
    child.once('exit', code => { clearTimeout(timer); reject(new Error(`Server exited ${code}: ${diagnostic}`)); });
    child.stderr.on('data', data => {
      diagnostic = (diagnostic + data).slice(-16384);
      const match = args[0] === 'mcp' ? diagnostic.match(/MCP web (http:\/\/127\.0\.0\.1:\d+\/)/) : args[0] === 'ai' ? diagnostic.match(/AI Activity web (http:\/\/127\.0\.0\.1:\d+\/)/) : diagnostic.match(/(http:\/\/127\.0\.0\.1:\d+\/)/);
      if (match) { clearTimeout(timer); accept(match[1]); }
    });
  });
  return {
    child, url,
    get stdout() { return stdout; },
    async close() {
      if (child.exitCode !== null || child.signalCode !== null) return;
      const exited = once(child, 'exit');
      child.kill('SIGTERM');
      const timer = setTimeout(() => child.kill('SIGKILL'), 1000);
      await exited;
      clearTimeout(timer);
    },
  };
}
