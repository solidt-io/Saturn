// Exercise both installed clients against local streaming endpoints with throwaway homes.
import {strict as assert} from "node:assert";
import {mkdirSync,mkdtempSync,rmSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {tmpdir} from "node:os";
import {SaturnClient} from "@saturn/protocol/client";
import {readToken,spawnDaemon} from "./saturnd.ts";

const codex=Bun.which("codex"), claude=Bun.which("claude");
if(!codex || !claude)throw Error("Install Codex and Claude to run this test");
const root=mkdtempSync(join(tmpdir(),"saturn-context-"));
const repo=join(root,"repo"), home=join(root,"saturn");
for(const dir of [repo,join(home,"config"),join(root,"codex"),join(root,"claude")])mkdirSync(dir,{recursive:true});
for(const args of [["init","-q"],["-c","user.name=t","-c","user.email=t@t","commit","-q","--allow-empty","-m","init"]])
  assert.equal(Bun.spawnSync(["git",...args],{cwd:repo}).exitCode,0);
const server=Bun.serve({hostname:"127.0.0.1",port:0,fetch(req){
  const path=new URL(req.url).pathname;
  const stream=(events:{type:string;[key:string]:unknown}[])=>new Response(events.map(event=>"event: "+event.type+"\ndata: "+JSON.stringify(event)+"\n\n").join(""),{headers:{"Content-Type":"text/event-stream"}});
  if(path.endsWith("/responses")){
    const response={id:"resp_demo",model:"gpt-5.4",object:"response",created_at:1};
    const item={id:"msg_demo",type:"message",role:"assistant",phase:"final_answer",content:[{type:"output_text",text:"Context ready",annotations:[]}]};
    return stream([
      {type:"response.created",response:{...response,status:"in_progress",output:[]}},
      {type:"response.output_item.added",output_index:0,item:{...item,content:[]}},
      {type:"response.output_text.delta",output_index:0,content_index:0,item_id:item.id,delta:"Context ready"},
      {type:"response.output_item.done",output_index:0,item},
      {type:"response.completed",response:{...response,status:"completed",output:[item],usage:{input_tokens:700,output_tokens:10,total_tokens:710}}}
    ]);
  }
  if(path.endsWith("/messages")){
    return stream([
      {type:"message_start",message:{id:"msg_abc",model:"claude-sonnet-4-6",type:"message",role:"assistant",content:[],stop_reason:null,usage:{input_tokens:600,cache_read_input_tokens:100,cache_creation_input_tokens:0,output_tokens:0}}},
      {type:"content_block_start",index:0,content_block:{type:"text",text:""}},
      {type:"content_block_delta",index:0,delta:{type:"text_delta",text:"Context ready"}},
      {type:"content_block_stop",index:0},
      {type:"message_delta",delta:{stop_reason:"end_turn"},usage:{output_tokens:10}},
      {type:"message_stop"}
    ]);
  }
  return Response.json({},{status:404});
}});
const base="http://127.0.0.1:"+server.port;
for(const key of Object.keys(process.env))if(!["PATH","LANG","SATURN_DAEMON_BIN","TMPDIR","USER"].includes(key))delete process.env[key];
Object.assign(process.env,{HOME:root,SATURN_HOME:home,CODEX_HOME:join(root,"codex"),CLAUDE_CONFIG_DIR:join(root,"claude"),ANTHROPIC_API_KEY:"local-only",ANTHROPIC_BASE_URL:base,CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:"1",DISABLE_AUTOUPDATER:"1"});
writeFileSync(join(root,"codex","config.toml"),`model_provider="fixture"
model_context_window=64000
[model_providers.fixture]
name="Fixture"
base_url="${base}/v1"
wire_api="responses"
`);
// Keep Codex on a private stdio app-server that exits with the test.
writeFileSync(join(root,"fixture-codex"),`#!/bin/sh
if [ "$2" = daemon ]; then exit 1; fi
exec "${codex}" "$@"
`,{mode:0o755});
writeFileSync(join(home,"config","config.toml"),`[agents.fixturecodex]
run="${root}/fixture-codex --model {model} {prompt}"
chat="codex"
[agents.fixtureclaude]
run="${claude} --model {model} {prompt}"
chat="claude"
`);
let daemon:Awaited<ReturnType<typeof spawnDaemon>>|undefined;
try {
  daemon=await spawnDaemon();
  const client=new SaturnClient("ws://127.0.0.1:"+daemon.port,readToken(home),false);
  try{
    await client.connect();
    const project=await client.call("projects.add",{paths:[repo],name:"demo"});
    for(const [agent,model,expected] of [["fixturecodex","gpt-5.4",710],["fixtureclaude","claude-sonnet-4-6",700]] as const){
      const {id}=await client.call("compose.start",{projectId:project.id,agent,model,prompt:"Reply Context ready",view:"chat",access:"auto"});
      for(let n=0;n<150;n++){
        const state=await client.call("chat.get",{id});
        if(!state.busy && state.items.some(i=>i.kind==="assistant" && i.text==="Context ready"))break;
        if(n===149 || state.items.some(i=>i.kind==="notice" && i.tone==="error"))throw Error(agent+" "+JSON.stringify(state.items.slice(-2)).slice(-500));
        await Bun.sleep(100);
      }
      const context=await client.call("chat.context",{id});
      console.log(agent,context);
      assert.equal(context?.used,expected);
      assert.ok(context?.limit && context.limit>expected);
      await client.call("chat.compact",{id});
      for(let n=0;n<100;n++){
        await Bun.sleep(100);
        const state=await client.call("chat.get",{id});
        if(!state.busy && state.items.some(i=>i.kind==="notice" && i.text==="Context compacted")){
          assert.equal(state.items.filter(i=>i.kind==="user").length,1);
          assert.equal((await client.call("chat.context",{id}))?.used,null);
          console.log(agent,"compaction passed");
          break;
        }
        if(n===99)throw Error(agent+" did not confirm compaction");
      }
    }
  } finally {client.close();}
} finally {
  await daemon?.close();
  server.stop(true);
  rmSync(root,{recursive:true,force:true});
}
