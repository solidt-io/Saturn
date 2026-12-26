// Optional real Pi smoke test. Run with `bun tests/pi.integration.ts` after building saturnd and saturn.
// The local model asks Pi for file and shell writes in a temporary project.
import { strict as assert } from "node:assert";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken, spawnDaemon } from "./saturnd.ts";

if (!Bun.which("pi")) throw new Error("This integration test requires Pi on PATH");
const root = mkdtempSync(join(tmpdir(), "saturn-pi-"));
const repo = join(root, "repo");
const file = join(repo, "hello.txt");
mkdirSync(repo);
for(const args of [["init","-q"],["-c","user.name=t","-c","user.email=t@t","commit","-q","--allow-empty","-m","init"]])
  assert.equal(Bun.spawnSync(["git",...args],{cwd:repo}).exitCode,0);
process.env.SATURN_HOME = join(root, "saturn");
process.env.PI_CODING_AGENT_DIR = join(root, "pi");
process.env.PI_CODING_AGENT_SESSION_DIR = join(root, "pi", "sessions");
mkdirSync(process.env.PI_CODING_AGENT_DIR);
writeFileSync(join(process.env.PI_CODING_AGENT_DIR,"settings.json"),JSON.stringify({compaction:{keepRecentTokens:12}}));
let turn = 0;
const started = Promise.withResolvers<void>();
const release = Promise.withResolvers<void>();
let steered = false;
let compacting = false;
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(request) {
    const body = await request.json() as { messages: { role: string }[] };
    const last=JSON.stringify(body.messages.at(-1));
    if(last.includes("hold the current turn")) {
      started.resolve();
      await release.promise;
    }
    if(last.includes("steer this turn")) steered=true;
    const done = compacting || body.messages.at(-1)?.role === "tool" || steered;
    const delta = done ? { role: "assistant", content: "done" } : {
      role: "assistant",
      tool_calls: [{
        index: 0, id: "call_" + ++turn, type: "function",
        function: last.includes("probe shell") ? {name:"bash",arguments:JSON.stringify({command:"printf approved > pi-shell-result"})} : { name: "write", arguments: JSON.stringify({ path: "hello.txt", content: "hello" }) },
      }],
    };
    const chunk = (delta: object, finish_reason: string | null) => "data: " + JSON.stringify({
      id: "chatcmpl-" + turn, object: "chat.completion.chunk", created: 1, model: "demo",
      choices: [{ index: 0, delta, finish_reason }],
      usage:finish_reason ? {prompt_tokens:700,completion_tokens:10,total_tokens:710}:undefined,
    }) + "\n\n";
    return new Response(chunk(delta, null) + chunk({}, done ? "stop" : "tool_calls") + "data: [DONE]\n\n",
      { headers: { "Content-Type": "text/event-stream" } });
  },
});
const localtest = {
  baseUrl: `http://127.0.0.1:${server.port}/v1`, api: "openai-completions",
  apiKey: "dummy", models: [{ id: "demo",contextWindow:64000 }],
};
writeFileSync(join(root, "pi", "models.json"), JSON.stringify({ providers: { localtest } }));
let daemon: Awaited<ReturnType<typeof spawnDaemon>> | undefined;
try {
  daemon = await spawnDaemon();
  const client = new SaturnClient(`ws://127.0.0.1:${daemon.port}`, readToken(process.env.SATURN_HOME), false);
  try {
    await client.connect();
    const project = await client.call("projects.add", { paths: [repo], name: "demo" });
    let id: string | undefined;
    for (const access of ["auto", "ask", "full", "plan"] as const) {
      if (id && access!=="plan") await client.call("chat.access", { id, access });
      let asked = false;
      const done = Promise.withResolvers<void>();
      const timeout = setTimeout(() => done.reject(new Error("Timed out waiting for Pi")), 15000);
      const off = client.on("chat.status", e => {
        if (id && e.sessionId !== id) return;
        if (e.approvals.length) {
          asked = true;
          void client.call("chat.approve", { id: e.sessionId, approval: e.approvals[0].id, decision: "deny" }).catch(done.reject);
        }
        if (!e.busy) done.resolve();
      });
      try {
        if (!id) {
          const session = await client.call("compose.start", {
            projectId: project.id, agent: "pi", model: "localtest/demo", prompt: "test", view: "chat", access:access==="plan"?"auto":access,
          });
          id = session.id;
        } else await client.call(access==="plan"?"chat.plan":"chat.send", { id, text: "test " + access });
        await done.promise;
        assert.equal(asked, access === "ask");
        assert.equal(existsSync(file), access !== "ask" && access !== "plan");
        const turns=await client.call("chat.turns",{id});
        assert.equal(turns.at(-1)?.plan,access==="plan");
        assert.deepEqual(turns.at(-1)?.changes?.files.map(f=>f.path),existsSync(file)?["hello.txt"]:[]);
        if(access==="auto"){
          const change={id,message:turns.at(-1)!.id,path:"hello.txt"};
          await client.call("chat.restoreFile",{...change,redo:false});
          assert.ok(!existsSync(file));
          await client.call("chat.restoreFile",{...change,redo:true});
          assert.equal(await Bun.file(file).text(),"hello");
        }
        const chat = await client.call("chat.get", { id });
        assert.equal(chat.items.filter(item => item.kind === "user").length, turn);
        assert.equal(chat.items.at(-1)?.kind, "assistant");
        console.log("Pi passed", access);
        rmSync(file, { force: true });
      } finally {
        clearTimeout(timeout);
        off();
      }
    }
    assert.ok(id);
    await client.call("chat.send",{id,text:"hold the current turn"});
    await Promise.race([started.promise,Bun.sleep(6000).then(()=>{throw Error("Pi did not start");})]);
    await client.call("chat.send",{id,text:"steer this turn"});
    release.resolve();
    for(let i=0;i<100;i++) {
      if(steered && !(await client.call("chat.get",{id})).busy) break;
      await Bun.sleep(100);
    }
    assert.ok(steered,"Pi received the steering prompt");
    const source = await client.call("chat.get",{id});
    const records=await client.call("chat.turns",{id});
    assert.equal(records.length,5,"Pi driver restarts must not reuse reply keys");
    for (const record of records) assert.ok(source.items.some(i=>i.kind==="assistant" && i.id===record.id),"Missing Pi reply "+record.id);
    assert.equal(source.busy,false);
    assert.deepEqual(source.items.filter(i=>i.kind==="user").slice(-2).map(i=>i.text),["hold the current turn","steer this turn"]);
    assert.deepEqual(await client.call("chat.context",{id}),{used:710,limit:64000});
    console.log("Pi steering and context passed");
    steered=false;
    const reply = source.items.find(item => item.kind === "assistant")!;
    const fork = await client.call("chat.branch", {id,message:reply.id,before:false});
    assert.equal(fork.ref,null);
    assert.equal(fork.access,"full");
    const initial = await client.call("chat.get",{id:fork.id});
    assert.deepEqual(initial.items.map(i=>i.kind),["user","assistant"]);
    await client.call("chat.send",{id:fork.id,text:"independent turn"});
    const history = async (c:SaturnClient) => {
      for (let n=0;n<100;n++) {
        const h = await c.call("chat.get",{id:fork.id});
        if (h.ready && !h.busy && h.items.filter(i=>i.kind==="assistant").length >= 2) return h;
        await Bun.sleep(100);
      }
      throw Error("Pi branch failed to restore prior and new turns");
    };
    const continued = await history(client);
    assert.equal(continued.items.filter(i=>i.kind==="user").length,2);
    assert.deepEqual((await client.call("chat.get",{id})).items,source.items);
    client.close();
    await daemon.close();
    daemon = await spawnDaemon();
    const restarted = new SaturnClient(`ws://127.0.0.1:${daemon.port}`,readToken(process.env.SATURN_HOME),false);
    try {
      await restarted.connect();
      const saved = await history(restarted);
      assert.deepEqual(await restarted.call("chat.turns",{id}),records);
      for(let n=0;n<100;n++){
        const reopened=await restarted.call("chat.get",{id});
        if(reopened.ready) {
          for(const record of records)assert.ok(reopened.items.some(i=>i.kind==="assistant" && i.id===record.id),"Lost Pi reply "+record.id);
          console.log("Pi reloaded all five turn records");
          break;
        }
        if(n===99)throw Error("Pi did not reopen");
        await Bun.sleep(100);
      }
      assert.equal(saved.items.filter(i=>i.kind==="user").length,2);
      assert.deepEqual(saved.items.slice(0,2), initial.items);
      console.log("Pi branch passed after daemon restart");
      rmSync(file,{force:true});
      const side=await restarted.call("compose.start",{projectId:project.id,agent:"pi",model:"localtest/demo",prompt:"side chat",view:"chat",access:"readonly"});
      for(let n=0;n<150;n++){
        const state=await restarted.call("chat.get",{id:side.id});
        assert.equal(state.approvals.length,0);
        if(!state.busy && state.items.some(i=>i.kind==="assistant" && i.text==="done"))break;
        if(n===149)throw Error("Read-only side chat did not complete");
        await Bun.sleep(100);
      }
      assert.equal(existsSync(file),false);
      await assert.rejects(restarted.call("chat.access",{id:side.id,access:"full"}));
      console.log("Pi read-only side chat blocked a write and an access change");
      const marker=join(repo,"pi-shell-result");
      const auto=await restarted.call("compose.start",{projectId:project.id,agent:"pi",model:"localtest/demo",prompt:"probe shell deny",view:"chat",access:"auto"});
      for(const decision of ["deny","allow"] as const){
        if(decision==="allow")await restarted.call("chat.send",{id:auto.id,text:"probe shell allow"});
        let answered=false;
        for(let n=0;n<150;n++){
          const state=await restarted.call("chat.get",{id:auto.id});
          if(!answered && state.approvals.length){
            assert.equal(existsSync(marker),false,"Shell ran before consent");
            await restarted.call("chat.approve",{id:auto.id,approval:state.approvals[0].id,decision});
            answered=true;
          }else if(answered && !state.busy)break;
          if(n===149)throw Error("Missing Pi Auto shell approval or completion for "+decision);
          await Bun.sleep(100);
        }
        assert.equal(existsSync(marker),decision==="allow");
      }
      assert.equal(await Bun.file(marker).text(),"approved");
      console.log("Pi Auto waited for consent, respected denial and ran the approved command");
      compacting=true;
      await restarted.call("chat.compact",{id});
      for(let n=0;n<100;n++){
        const state=await restarted.call("chat.get",{id});
        if(!state.busy){
          assert.ok(state.items.some(i=>i.kind==="notice" && i.text==="Context compacted"),JSON.stringify(state.items.slice(-1)).slice(-300));
          assert.equal((await restarted.call("chat.context",{id}))?.used,null);
          console.log("Pi manual compaction passed");
          break;
        }
        if(n===99)throw Error("Pi stayed busy after compaction");
        await Bun.sleep(100);
      }
    } finally { restarted.close(); }
  } finally { client.close(); }
} finally {
  server.stop(true);
  await daemon?.close();
  rmSync(root, { recursive: true, force: true });
}
