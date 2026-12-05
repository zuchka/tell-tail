const vi = n => { const out=[]; while(n>127){out.push((n&127)|128); n=Math.floor(n/128);} out.push(n); return Buffer.from(out); };
const msg = (n,b) => Buffer.concat([vi(n*8+2),vi(b.length),b]);
export const attr = (k,v) => msg(6,Buffer.concat([msg(1,Buffer.from(k)),msg(2,msg(1,Buffer.from(v)))]));
export const record = (id, success='true', ns='mcp__codex_apps__railway') => Buffer.concat(Object.entries({'event.name':'codex.tool_result',tool_name:'_search_docs',tool_namespace:ns,mcp_server:'codex_apps','conversation.id':'PRIVATE_CHAT',call_id:id,duration_ms:'123',success,arguments:'PRIVATE_ARGUMENTS',output:'PRIVATE_BALANCE'}).map(([k,v])=>attr(k,v)));
export const batch = records => msg(1,msg(2,Buffer.concat(records.map(r=>msg(2,r)))));
