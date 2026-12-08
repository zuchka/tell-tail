import {test} from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp,writeFile,readFile,appendFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {chromium,monitorDesktop,root} from './helpers.mjs';
async function until(check){const end=Date.now()+10000;while(!await check()){assert.ok(Date.now()<end,'Timed out waiting for collector');await new Promise(r=>setTimeout(r,25));}}

test('desktop timeline freezes evidence, filters all retained data, and supports inspection and themes',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-activity-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const file=join(dir,'desktop.log');await writeFile(file,await readFile(join(root,'tests/fixtures/desktop-activity.log')));
  const server=await monitorDesktop(['--source','codex-desktop','--log-dir',dir]);t.after(()=>server.close());
  const browser=await chromium.launch();t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width:1280,height:800},colorScheme:'dark'});
  await page.context().grantPermissions(['clipboard-read','clipboard-write'],{origin:server.url});
  const errors=[],external=[];page.on('pageerror',e=>errors.push(e.message));page.on('request',r=>{if(!r.url().startsWith(server.url))external.push(r.url());});
  await page.goto(server.url+'activity');await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===12);
  assert.equal(await page.locator('[data-view="activity"]').getAttribute('aria-current'),'page');
  assert.doesNotMatch(await page.locator('body').textContent(),/PRIVATE_/);
  await page.locator('#pause').click();const count=await page.locator('#view-count').textContent(),axis=await page.locator('#lanes').innerHTML();
  await appendFile(file,`${new Date().toISOString()} info [electron-message-handler] chatgpt_pubsub_transport_opened\n`);
  await until(async()=> (await(await fetch(server.url+'api/activity/snapshot')).json()).retained_items===15);
  assert.equal(await page.locator('#view-count').textContent(),count);assert.equal(await page.locator('#lanes').innerHTML(),axis);
  await page.locator('button[data-category="connections"]').click();await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===3);
  const closed=page.locator('#rows .event-row').filter({hasText:'ChatGPT transport closed'});await closed.click();
  await page.waitForFunction(()=>document.getElementById('detail-content').textContent.includes('not proof of failure'));
  assert.match(await page.locator('#detail-content').textContent(),/Closed observed/);
  await page.locator('#copy').click();const copy=await page.evaluate(()=>navigator.clipboard.readText());assert.doesNotMatch(copy,/PRIVATE_/);assert.match(copy,/Metadata only/);
  await page.keyboard.press('Escape');assert.equal(await page.locator('#inspector').evaluate(d=>d.open),false);assert.equal(await closed.evaluate(n=>n===document.activeElement),true);
  await page.locator('#pause').click();await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===4);
  await page.locator('[data-view="problems"]').click();await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===1);
  assert.match(await page.locator('#rows').textContent(),/Recovery observed/);
  await page.locator('#rows .event-row').click();await page.waitForFunction(()=>document.getElementById('detail-content').textContent.includes('Failure group'));
  assert.match(await page.locator('#detail-content').textContent(),/Sign in/);await page.keyboard.press('Escape');
  await page.locator('[data-view="sources"]').click();await page.waitForFunction(()=>document.getElementById('sources-view').textContent.includes('Unrecognized records'));
  assert.match(await page.locator('#sources-view').textContent(),/Local call inspection is off/);
  await page.locator('[data-view="activity"]').click();await page.locator('#clear').click();await page.locator('#pending').click();
  await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===13);
  await page.locator('#rows .event-row').filter({hasText:'Browser runtime reported ready'}).click();await page.waitForFunction(()=>document.getElementById('detail-title').textContent.includes('Browser runtime'));
  for(const width of [1440,1280,1024,768,390,320]){
    await page.setViewportSize({width,height:900});
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true,`overflow at ${width}`);
  }
  await page.setViewportSize({width:1280,height:800});
  const geometry=await page.locator('.event-row').evaluateAll(rows=>({first:rows[0].getBoundingClientRect().top,visible:rows.filter(r=>r.getBoundingClientRect().bottom<=780).length}));
  assert.ok(geometry.first<=300,`first row at ${geometry.first}`);assert.ok(geometry.visible>=7);
  await page.screenshot({path:join(tmpdir(),'tell-tail-activity-production-dark.png')});
  await page.keyboard.press('Escape');
  await page.locator('#theme').click();await page.locator('#theme').click();
  await page.screenshot({path:join(tmpdir(),'tell-tail-activity-production-light.png')});
  await page.locator('#density').click();assert.equal(await page.locator('html').getAttribute('data-density'),'compact');
  assert.deepEqual(errors,[]);assert.deepEqual(external,[]);
});

const vi=n=>{const out=[];while(n>127){out.push((n&127)|128);n=Math.floor(n/128);}out.push(n);return Buffer.from(out);};
const msg=(n,b)=>Buffer.concat([vi(n*8+2),vi(b.length),b]);
const attr=(k,v)=>msg(6,Buffer.concat([msg(1,Buffer.from(k)),msg(2,msg(1,Buffer.from(v)))]));
const record=(id,success='true',ns='mcp__codex_apps__railway')=>Buffer.concat(Object.entries({'event.name':'codex.tool_result',tool_name:'_search_docs',tool_namespace:ns,mcp_server:'codex_apps','conversation.id':'PRIVATE_CHAT',call_id:id,duration_ms:'123',success,arguments:'PRIVATE_ARGUMENTS',output:'PRIVATE_BALANCE'}).map(([k,v])=>attr(k,v)));
const batch=records=>msg(1,msg(2,Buffer.concat(records.map(r=>msg(2,r)))));

test('unified tool activity freezes revisions, pages dense data and searches beyond the first page',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-activity-tools-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const config=join(dir,'otel.toml'),key=join(dir,'key');
  const server=await monitorDesktop(['--source','codex-desktop','--log-dir',dir,'--trace-port','0','--trace-token-file',key,'--trace-config-out',config]);t.after(()=>server.close());
  const fragment=await readFile(config,'utf8'),endpoint=fragment.match(/endpoint = "([^"]+)"/)[1],credential=(await readFile(key,'utf8')).trim();
  const post=async records=>{const response=await fetch(endpoint,{method:'POST',headers:{'Content-Type':'application/x-protobuf','x-tell-tail-probe-key':credential},body:batch(records)});assert.equal(response.status,200);};
  const browser=await chromium.launch();t.after(()=>browser.close());const page=await browser.newPage({viewport:{width:1280,height:800}});const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(server.url+'activity');await post([record('PRIVATE_A')]);
  await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===1);
  assert.match(await page.locator('#rows').textContent(),/railway.*Execution succeeded/s);
  await page.locator('#pause').click();
  await post([record('PRIVATE_A','false'),record('PRIVATE_B','false','mcp__codex_apps__google_drive')]);
  await until(async()=> (await(await fetch(server.url+'api/activity/snapshot')).json()).retained_items===2);
  assert.equal(await page.locator('#rows .event-row').count(),1);assert.match(await page.locator('#rows').textContent(),/Execution succeeded/);
  await page.locator('#rows .event-row').click();await page.waitForFunction(()=>document.getElementById('detail-title').textContent.includes('railway'));
  assert.match(await page.locator('#detail-content').textContent(),/Reported success/);assert.doesNotMatch(await page.locator('body').textContent(),/PRIVATE_/);
  await page.keyboard.press('Escape');await page.locator('#pause').click();
  await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===2);
  assert.match(await page.locator('#rows').textContent(),/Conflicting evidence/);
  await post(Array.from({length:200},(_,i)=>record(`PRIVATE_${i}`,'true','mcp__codex_apps__sample')));
  await page.waitForFunction(()=>document.getElementById('view-count').textContent==='202 items');
  assert.ok(await page.locator('#rows .event-row').count()<=100);
  await page.locator('#older').click();await page.waitForFunction(()=>document.getElementById('page-note').textContent.includes('202 matches'));
  await page.locator('#search').fill('railway');await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===1&&document.getElementById('rows').textContent.includes('railway'));
  assert.match(await page.locator('#rows').textContent(),/Conflicting evidence/);assert.deepEqual(errors,[]);
  await page.goto(server.url+'activity/reliability?range=all');
  const sample=page.locator('#results tr').filter({has:page.locator('strong').filter({hasText:'sample'})});
  await sample.locator('[data-metric=p95]').click();
  await page.getByRole('link',{name:'Show witness in ranked sample'}).click();
  const witness=page.locator('tr[data-witness]');
  await witness.waitFor();
  assert.match(await witness.textContent(),/^190 · Record /);
  assert.equal(await page.locator('tbody tr').first().getAttribute('data-witness'),'true');

});

test('opening related evidence keeps the applied filters and never enables hidden diagnostics',async t=>{
  const server=await monitorDesktop(['--demo']);
  t.after(()=>server.close());
  const browser=await chromium.launch();
  t.after(()=>browser.close());
  const page=await browser.newPage();
  page.setDefaultTimeout(7000);
  const reads=[];
  page.on('request',r=>{
    const url=new URL(r.url());
    if (url.pathname.startsWith('/api/activity/')) reads.push(url);
  });
  await page.goto(server.url+'activity?view=tools');
  await page.locator('.event-row').first().waitFor();
  await page.locator('#pause').click();
  await page.locator('button[data-category="tools"]').click();
  await page.locator('#search').fill('demo-deploy');
  await page.waitForFunction(()=>document.querySelectorAll('.event-row').length===1);
  const items=()=>reads.filter(url=>url.pathname.endsWith('/items'));
  const original=items().at(-1).searchParams;
  assert.equal(original.get('q'),'demo-deploy');
  await page.locator('.event-row').click();
  const inspector=page.locator('#detail-content');
  for(const name of ['Linked evidence','Nearby in time']) {
    const next=page.waitForRequest('**/api/activity/items?*');
    await inspector.getByText(name,{exact:true}).click();
    const q=new URL((await next).url()).searchParams;
    for(const [key,value] of original) assert.equal(q.get(key),value,key);
    assert.equal(q.has('diagnostics'),false);
    assert.ok(name==='Linked evidence' ? q.has('scope') : q.has('since') && q.has('until'));
  }
  assert.equal(reads.filter(u=>u.pathname.endsWith('/events')).length,1);
  assert.ok(reads.every(u=>!u.searchParams.has('input')));
});

test('empty, expired and restarted views stay explicit; exact times and narrow inspection are accessible',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'tell-tail-activity-states-'));t.after(()=>rm(dir,{recursive:true,force:true}));
  const file=join(dir,'desktop.log');await writeFile(file,'');
  let server=await monitorDesktop(['--source','codex-desktop','--log-dir',dir]);t.after(()=>server.close());
  const browser=await chromium.launch();t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width:1280,height:800},reducedMotion:'reduce'});
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(server.url+'activity');await page.waitForFunction(()=>!document.getElementById('pause').disabled);
  assert.match(await page.locator('#empty').textContent(),/Waiting for recognized activity/);
  await appendFile(file,await readFile(join(root,'tests/fixtures/desktop-activity.log'),'utf8'));
  await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===12);
  await page.locator('#exact-times').click();assert.equal(await page.locator('#times-dialog').evaluate(d=>d.open),true);
  await page.locator('#times-values button').first().click();
  await page.waitForFunction(()=>document.getElementById('time-range').value==='custom');
  assert.ok(await page.locator('#rows .event-row').count()>0);
  await page.locator('#clear').click();await page.locator('#pending').click();
  await page.locator('#feed').evaluate(n=>n.scrollTop=120);
  await page.waitForFunction(()=>document.getElementById('display-note').textContent.includes('fixed view'));
  const anchor=await page.locator('#rows .event-row').first().getAttribute('data-id');
  const snapshot=async()=>(await fetch(server.url+'api/activity/snapshot')).json();
  const before=await snapshot();
  const burst=300;
  const stamp=new Date().toISOString();
  await appendFile(file,Array.from({length:burst},()=>`${stamp} info [AppServerConnection] response_routed method=thread/read durationMs=12\n`).join(''));
  await until(async()=>{
    const current=await snapshot();
    return current.retained_items+Number(current.evicted_items)===before.retained_items+Number(before.evicted_items)+burst;
  });
  const {evicted_items:evicted}=await snapshot();
  assert.ok(Number(evicted)>0);
  assert.equal(await page.locator('#rows .event-row').first().getAttribute('data-id'),anchor);
  await page.locator('#rows .event-row').first().click();
  await page.waitForFunction(()=>!document.getElementById('detail-content').textContent.includes('Loading evidence'));
  assert.match(await page.locator('#detail-content').textContent(),/no longer retained/);
  await page.keyboard.press('Escape');await page.locator('#pending').click();
  // The status note clears when refresh starts. Wait for the replacement page to render.
  await page.waitForFunction(count=>document.getElementById('retention').textContent.includes(` · ${count} items evicted`),evicted);
  // A 640px CSS viewport models the reflow required at 200% on a 1280px display.
  await page.setViewportSize({width:640,height:400});await page.locator('#rows .event-row').first().click();
  await page.waitForFunction(()=>!document.getElementById('copy').disabled);
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  assert.equal(await page.locator('#inspector').evaluate(n=>n.matches(':modal')),true);
  assert.equal(await page.locator('#inspector').evaluate(n=>getComputedStyle(n).animationName),'none');
  await page.locator('#copy').focus();await page.keyboard.press('Shift+Tab');
  assert.equal(await page.evaluate(()=>document.getElementById('inspector').contains(document.activeElement)),true);
  await page.keyboard.press('Escape');
  const port=new URL(server.url).port;await server.close();
  await page.waitForFunction(()=>document.getElementById('connection').textContent==='Disconnected');
  await writeFile(file,'');
  server=await monitorDesktop(['--source','codex-desktop','--log-dir',dir,'--web-port',port]);
  await page.waitForFunction(()=>document.getElementById('display-note').textContent.includes('Collector restarted'));
  assert.equal(await page.locator('#rows .event-row').count(),12);
  await page.locator('#pending').click();await page.waitForFunction(()=>document.querySelectorAll('#rows .event-row').length===0);
  assert.equal(await page.locator('#connection').textContent(),'Connected locally');
  assert.deepEqual(errors,[]);
});


test('tablet grids keep the feed beside navigation and touch controls remain usable',async t=>{
  const server=await monitorDesktop(['--demo']);t.after(()=>server.close());
  const browser=await chromium.launch();t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width:1280,height:800}});
  await page.goto(server.url+'activity');await page.waitForFunction(()=>document.querySelectorAll('.event-row').length>=10);
  await page.locator('#pause').click();
  for(const width of [1440,1280,1200,1100,1024]){
    await page.setViewportSize({width,height:800});
    const box=await page.evaluate(()=>({main:document.querySelector('.main').getBoundingClientRect().toJSON(),nav:document.querySelector('.sidebar').getBoundingClientRect().toJSON(),first:document.querySelector('.event-row').getBoundingClientRect().toJSON()}));
    assert.ok(box.main.left>=box.nav.right,`feed beside sidebar at ${width}`);
    assert.ok(box.main.top<80,`feed starts at top at ${width}`);
    assert.ok(box.main.width>width*.7,`feed has remaining width at ${width}`);
    assert.ok(box.first.top<350,`evidence visible at ${width}`);
    assert.equal(await page.locator('#exact-times').isVisible(),true);
  }
  for(const theme of ['dark','light']){
    const minimum=await page.evaluate(theme=>{
      document.documentElement.dataset.theme=theme;
      const style=getComputedStyle(document.documentElement),c=n=>style.getPropertyValue('--'+n).trim();
      const lum=color=>{let s=color.slice(1);if(s.length===3)s=[...s].map(c=>c+c).join('');const a=s.match(/../g).map(v=>parseInt(v,16)/255).map(v=>v<=.04045?v/12.92:((v+.055)/1.055)**2.4);return .2126*a[0]+.7152*a[1]+.0722*a[2];};
      const ratio=(a,b)=>{a=lum(c(a));b=lum(c(b));return (Math.max(a,b)+.05)/(Math.min(a,b)+.05);};
      return {text:Math.min(...['text','muted','accent','info','warning','error'].flatMap(a=>['canvas','surface','subtle','selection'].map(b=>ratio(a,b)))),control:Math.min(...['canvas','surface'].map(b=>ratio('control-border',b)))};
    },theme);
    assert.ok(minimum.text>=4.5,`${theme} text contrast ${minimum.text}`);
    assert.ok(minimum.control>=3,`${theme} control contrast ${minimum.control}`);
  }
  const touch=await browser.newPage({viewport:{width:320,height:640},hasTouch:true,isMobile:true});
  await touch.goto(server.url+'activity');await touch.waitForFunction(()=>document.querySelectorAll('.event-row').length>=10);
  assert.equal(await touch.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  const heights=await touch.locator('.nav-links button,.categories button,.header-actions button,#exact-times').evaluateAll(nodes=>nodes.map(n=>n.getBoundingClientRect().height));
  assert.ok(heights.every(h=>h>=44),`touch target heights ${heights}`);
});
