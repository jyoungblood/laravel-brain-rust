// Exercise the public stdio transport through the official MCP SDK, not a mock server.
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync, spawn } from 'node:child_process';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
const binary = resolve(process.argv[2] ?? 'target/debug/laravel-brain');
const dir = mkdtempSync(`${tmpdir()}/brain-mcp-`);
const fixtureRoot = process.env.BRAIN_FIXTURE_ROOT ?? resolve(dir, 'fixtures');
if (!process.env.BRAIN_FIXTURE_ROOT) {
  execFileSync(fileURLToPath(new URL('../prepare-fixtures.sh', import.meta.url)), [fixtureRoot]);
}
const project = resolve(fixtureRoot, 'lifecycle');
const snapshot = `${dir}/scan.json`;
const catalogue = `${dir}/catalogue.json`;
writeFileSync(catalogue,JSON.stringify({driver:'sqlite',tables:{users:{schema:{table:'users',columns:[],indexes:[],foreignKeys:[]},stats:{rows:null}}}}));
execFileSync(binary,['scan','--project',project,'--store',snapshot,'--catalogue',catalogue]);
const client = new Client({name:'laravel-brain-acceptance',version:'1.0.0'});
let server;
let transport;
if (process.argv.includes('--http')) {
  server = spawn(binary,['serve','--project',project,'--store',snapshot,'--catalogue',catalogue,'--port','0'],{stdio:['ignore','ignore','pipe']});
  const endpoint = await new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>reject(new Error('HTTP fixture startup timed out')),15000);
    server.once('error',reject);
    server.once('exit',code=>reject(new Error(`HTTP fixture exited ${code}`)));
    server.stderr.on('data',bytes=>{const match=String(bytes).match(/http:\/\/127\.0\.0\.1:\d+\/_laravel-brain\//);if(match){clearTimeout(timer);resolve(match[0]+'mcp');}});
  });
  transport = new StreamableHTTPClientTransport(new URL(endpoint));
} else {
  transport = new StdioClientTransport({command:binary,args:['mcp','--project',project,'--store',snapshot,'--catalogue',catalogue]});
}
try {
  await client.connect(transport);
  await client.ping();
  const {tools} = await client.listTools();
  assert.equal(tools.length,10);
  const invoke = async (name,args={},parseJson=true) => {
    const result=await client.callTool({name,arguments:args});
    assert.equal(result.isError,false,`${name}: ${JSON.stringify(result)}`);
    return parseJson ? JSON.parse(result.content[0].text) : result.content[0].text;
  };
  const manifest=await invoke('brain_get_manifest');
  const graph=await invoke('brain_get_graph');
  const node=graph.nodes.find(n=>n.type==='action' && n.data.file);
  assert(node);
  await invoke('brain_get_context',{nodeId:node.id,budget:2000,format:'json'});
  await invoke('brain_find_usages',{nodeId:node.id});
  await invoke('brain_get_route_security',{uriContains:'orders'});
  const tab=manifest.tabs[0];
  await invoke('brain_get_subgraph',{tabId:tab.id});
  assert.match(await invoke('brain_get_agent_rules',{target:'agents'},false),/^# /);
  assert.match(await invoke('brain_get_context',{route:'/API/ORDERS',format:'markdown'},false),/^# /);
  const filtered=await invoke('brain_get_graph',{nodeTypes:['route','model']});
  assert(filtered.nodes.every(n=>['route','model'].includes(n.type))); 
  assert('history' in await invoke('brain_get_file_history',{nodeId:node.id}));
  const ranked=await invoke('brain_get_riskiest_files',{limit:1});
  assert(ranked.count<=1 && ranked.files.length===ranked.count);
  const rescan=await invoke('brain_rescan');
  assert.equal(rescan.routes,manifest.totalRoutes);
  assert(rescan.nodes>0 && rescan.edges>0 && Number.isInteger(rescan.commands));
  const refreshed = await invoke('brain_get_graph');
  assert.equal(refreshed.nodes.find(n=>n.id==='model::crate::models::User').data.schemaSource,'sqlite database catalogue','MCP rescan must preserve explicit catalogue settings');
  assert.equal((await client.listResources()).resources.length,1);
  assert.equal((await client.listResourceTemplates()).resourceTemplates.length,1);
  for (const uri of ['brain://manifest',`brain://subgraph/${tab.id}`]) {
    const r=await client.readResource({uri});
    assert.equal(r.contents[0].mimeType,'application/json');
    JSON.parse(r.contents[0].text);
  }
  const missing=await client.callTool({name:'brain_get_subgraph',arguments:{tabId:'missing'}});
  assert.equal(missing.isError,true);
  await assert.rejects(()=>client.readResource({uri:'brain://missing'}));
  await assert.rejects(()=>client.callTool({name:'brain_find_usages',arguments:{}}));
  console.log(`${server ? 'HTTP' : 'stdio'} Official MCP SDK: handshake, ping, all 10 tools, both resources, templates, and error contracts passed`);
} finally { await client.close(); if(server) {server.kill('SIGINT'); await new Promise(resolve=>server.once('exit',resolve));} rmSync(dir,{recursive:true,force:true}); }
