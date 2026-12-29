use saturn_rune::provider::Adapter;
use serde_json::{json,Value};

const VIBE:&str=include_str!("../../../packages/rune/mistral-vibe/vibe.rn");

fn model()->Value {
    json!({"alias":"deepseek-demo","displayName":"Test DeepSeek","source":"catalog","thinking":"high",
        "supportsImages":true,"thinkingLevels":["low","high"],"requires":null,"missingApiKey":null})
}
fn config()->Value {
    json!({"activeModel":model(),"models":[model(),
        {"alias":"upgrade","source":"catalog","requires":{"kind":"higher_plan"}},
        {"alias":"other-key","source":"catalog","missingApiKey":{"provider":"external"}},
        {"alias":"repo","source":"project"}]})
}
struct Script{
    adapter:Adapter,
    state:Value,
}
impl Script{
    fn new()->Self{
        Self{adapter:Adapter::compile("vibe.rn",VIBE).unwrap(),state:json!({})}
    }
    fn event(&mut self,e:Value)->Vec<Value>{
        let kind=format!("{} {} {}",e["kind"],e["key"],e["method"]);
        let (s,ops)=self.adapter.step(self.state.take(),e).unwrap_or_else(|e|panic!("{kind}: {e:#}"));
        self.state=s;
        ops
    }
    fn reply(&mut self,key:&str,result:Value)->Vec<Value>{
        self.event(json!({"kind":"reply","key":key,"result":result,"error":null}))
    }
    fn init(&mut self,model:&str,session:&str){
        let init=self.event(json!({"kind":"open","access":"ask","model":model,"effort":"high","cwd":"/private/project",
            "session":session,"mcp":{"name":"saturn","command":"saturn","args":["mcp"],"env":{"SATURN_URL":"local"}}}));
        assert_eq!(init[0]["method"],"initialize");
        let init=self.reply("init",json!({"protocolVersion":1,"cliAuthMechanism":"oidc"}));
        assert_eq!(init[0]["method"],"initialized");
        assert_eq!(init[1]["method"],"config/read");
    }
}
#[test]
fn catalog_keeps_only_signed_in_models_and_refuses_silent_fallback(){
    let mut s=Script::new();
    s.event(json!({"kind":"probe","cwd":"/test","refresh":true}));
    let p=s.reply("init",json!({"protocolVersion":1,"cliAuthMechanism":"oidc"}));
    assert_eq!(p[1]["params"]["refreshModelCatalog"],true);
    let list=s.reply("catalog",json!({"config":config()}));
    assert_eq!(list[0]["models"],json!([{"id":"deepseek-demo","label":"Test DeepSeek","images":true,"efforts":["low","high"]}]));
    for model in ["upgrade","other-key","repo","unavailable"]{
        s.init(model,"");
        let refused=s.reply("catalog",json!({"config":config()}));
        assert_eq!(refused[0]["kind"],"error");
    }
    s.event(json!({"kind":"probe","cwd":"/test","refresh":true}));
    let refusal=s.reply("init",json!({"protocolVersion":1,"cliAuthMechanism":"api_key"}));
    assert_eq!(refusal[0]["kind"],"error");
}

impl Script {
    fn open(&mut self,session:&str) {
        self.init("deepseek-demo",session);
        let x=self.reply("catalog",json!({"config":config()}));
        assert_eq!(x[0]["method"],if session.is_empty(){"session/start"}else{"session/resume"});
        let args=&x[0]["params"];
        assert_eq!(args["agentConfig"]["approvalPolicy"],"ask");
        assert_eq!(args["agentConfig"]["trustWorkspace"],false);
        assert_eq!(args["agentConfig"]["mcpServers"][0]["transport"],"stdio");
        let o=self.reply("open",json!({"state":{"session":{"id":"session01","approvalPolicy":{"name":"ask"}}}}));
        if !session.is_empty(){
            assert_eq!(o[0]["method"],"config/model/write");
            assert_eq!(o[0]["params"]["sessionOnly"],true);
            self.reply("model",json!({}));
        }
        let v=self.reply("verify",json!({"config":config()}));
        assert_eq!(v[0]["method"],"account/read");
        let acc=self.reply("account",json!({"account":{"status":"ready","plan":{"kind":"chat"},"budget":{"usagePercentage":12.5,"resetAt":"2026-01-02T03:04:05Z","windows":[{"name":"week","usagePercentage":20}]}}}));
        assert_eq!(acc[0]["windows"][1]["label"],"week");
        assert!(acc[0]["overageEnabled"].is_null());
        assert_eq!(acc[1]["kind"],"ready");
        assert_eq!(acc[1]["modelId"],"deepseek-demo");
    }
    fn notify(&mut self,method:&str,mut params:Value)->Vec<Value> {
        params["sessionId"]=json!("session01");
        self.event(json!({"kind":"notify","method":method,"params":params}))
    }
    fn send(&mut self){
        let sent=self.event(json!({"kind":"send","id":"u01","text":"Hello","images":[{"path":"/image.png","mime":"image/png"}]}));
        assert_eq!(sent[0]["params"]["message"][1]["attachment"]["mimeType"],"image/png");
        let turn=json!({"id":"t","status":"in_progress"});
        self.notify("turn/started",json!({"turn":turn}));
        self.reply("start",json!({"turn":turn}));
    }
}

#[test]
fn streaming_stats_and_resumption(){
    let mut s=Script::new();
    s.open("");
    s.send();
    let started=s.notify("history/entryAdded",json!({"turnId":"t","entry":{"id":"msg","type":"message","role":"assistant","content":[{"type":"text","text":"Hi "}]}}));
    assert_eq!(started[0]["text"],"Hi ");
    let stream=s.notify("history/entryUpdated",json!({"entryId":"msg","patch":[{"op":"append","path":"/content/0/text","value":"there"}]}));
    assert_eq!(stream[0]["text"],"there");
    let stats=s.notify("session/statsUpdated",json!({"stats":{"contextTokens":300,"lastTurnPromptTokens":35,"lastTurnCompletionTokens":12,"lastTurnCachedTokens":5},"contextWindow":64000}));
    assert_eq!(stats[0]["used"],300);
    let finish=s.notify("turn/completed",json!({"turn":{"id":"t","status":"completed"}}));
    assert_eq!(finish[0]["used"]["input"],30);
    assert_eq!(finish[1]["kind"],"finish");
    assert_eq!(finish[2]["key"],"budget");
    s.open("session01");
}

#[test]
fn confirms_subscription_and_selected_model_before_accepting_text() {
    let mut s=Script::new();
    s.open("");
    for account in [
        json!({"status":"unavailable"}),
        json!({"status":"ready","plan":{"kind":"api"}}),
        json!({"status":"ready","plan":{"kind":"chat"},"apiKey":{"scope":"workspace"}}),
        json!({"status":"unauthorized","plan":{"kind":"chat"}}),
        json!({"status":"missing_key"}),
    ]{
        let refused=s.reply("account",json!({"account":account}));
        assert_eq!(refused[0],json!({"kind":"limits","windows":[]}));
        assert_eq!(refused[1]["kind"],"error");
        assert!(refused[1]["message"].as_str().unwrap().contains("No message was sent"));
    }
    let accepted=s.reply("account",json!({"account":{
        "status":"ready","plan":{"kind":"chat"},"budget":{"usagePercentage":105.5,"paygEnabled":true}}}));
    assert_eq!(accepted[0]["windows"][0]["used"],105.5);
    assert_eq!(accepted[0]["overageEnabled"],true);
    assert_eq!(accepted[1]["kind"],"notice");
    assert_eq!(accepted[2]["kind"],"ready");
    for (field,wrong) in [("thinking","low"),("alias","unexpected"),("source","config")]{
        let mut data=config();
        data["activeModel"][field]=json!(wrong);
        assert_eq!(s.reply("verify",json!({"config":data}))[0]["kind"],"error");
    }
    s.init("deepseek-demo","original");
    s.reply("catalog",json!({"config":config()}));
    let swapped=s.reply("open",json!({"state":{"session":{"id":"stranger"}}}));
    assert_eq!(swapped[0]["kind"],"error");
}

#[test]
fn callbacks_never_escalate_or_settle_another_turn() {
    let mut s=Script::new();
    s.open("");
    s.send();
    let mut request=json!({"kind":"request","id":"transport","method":"callback/call","params":{
        "callback":{"callbackId":"permission","turnId":"another","sessionId":"session01","title":"Run command",
            "detail":{"kind":"approval","effect":{"kind":"shell","input":{"command":"cargo test"}},
            "requiredPermissions":[{"kind":"process"}],"outsideDefaultScope":true,
            "choices":["approve","approve_for_session","approve_permanently","deny"]}}}});
    assert_eq!(s.event(request.clone())[0]["kind"],"reject");
    request["params"]["callback"]["turnId"]=json!("t");
    let ops=s.event(request.clone());
    assert_eq!(ops[0]["kind"],"respond");
    assert_eq!(ops[1]["kind"],"ask");
    let details=ops[1]["approval"]["detail"].as_str().unwrap();
    assert!(details.contains("cargo test") && details.contains("process") && details.contains("Outside"));
    assert_eq!(s.event(request.clone()).len(),1);
    let response=s.event(json!({"kind":"answer","id":"permission","decision":"always","answers":null}));
    assert_eq!(response[0]["method"],"callback/result");
    assert_eq!(response[0]["params"]["result"]["output"]["decision"],json!({"type":"approve_for_session"}));
    assert_eq!(s.reply("answer-permission",json!({})),[json!({"kind":"answered","id":"permission"})]);
    request["params"]["callback"]["detail"]["choices"]=json!(["approve_permanently","cancel_turn"]);
    s.event(request);
    let response=s.event(json!({"kind":"answer","id":"permission","decision":"always","answers":null}));
    assert_eq!(response[0]["params"]["result"]["output"]["decision"]["type"],"cancel_turn");
    s.notify("turn/completed",json!({"turn":{"id":"t","status":"interrupted"}}));
    assert!(s.event(json!({"kind":"answer","id":"permission","decision":"allow","answers":null})).is_empty());
}

#[test]
fn steering_and_interrupt_are_bound_to_the_announced_turn(){
    let mut s=Script::new();
    s.open("");
    for interrupt in [false,true] {
        let start=s.event(json!({"kind":"send","id":"u","text":"First","images":[]}));
        assert_eq!(start[0]["method"],"turn/start");
        assert!(s.event(json!({"kind":"steer","id":"u2","text":"Correction","images":[]})).is_empty());
        if interrupt {assert!(s.event(json!({"kind":"interrupt"})).is_empty());}
        let turn=json!({"id":"current"});
        let ops=s.notify("turn/started",json!({"turn":turn}));
        assert_eq!(ops.len(),1);
        assert_eq!(ops[0]["method"],if interrupt{"turn/interrupt"}else{"turn/steer"});
        assert_eq!(ops[0]["params"]["expectedTurnId"],"current");
        assert!(s.reply("start",json!({"turn":turn})).is_empty());
        assert!(s.notify("turn/completed",json!({"turn":{"id":"different","status":"completed"}})).is_empty());
        let done=s.notify("turn/completed",json!({"turn":{"id":"current","status":"completed"}}));
        assert_eq!(done[0]["kind"],"finish");
    }
}

#[test]
fn rechecks_the_selected_account_and_model_without_receiving_the_next_prompt(){
    let mut s=Script::new();
    s.open("");
    let begin=json!({"kind":"preflight","id":"next","hasImages":false});
    for plan in ["chat","mistral_code","api"]{
        let request=s.event(begin.clone());
        assert_eq!(request[0]["method"],"config/read");
        let account=s.reply("verify",json!({"config":config()}));
        assert_eq!(account[0]["method"],"account/read");
        let output=s.reply("account",json!({"account":{"status":"ready","plan":{"kind":plan}}}));
        assert_eq!(output[0],json!({"kind":"limits","windows":[]}));
        if plan=="api"{
            assert_eq!(output[1]["kind"],"error");
        }else{
            assert_eq!(output[1..],[json!({"kind":"prepared","id":"next"})]);
        }
    }
    let mut changed=config();
    changed["activeModel"]["alias"]=json!("another");
    s.event(begin.clone());
    let output=s.reply("verify",json!({"config":changed}));
    assert_eq!(output[0]["kind"],"error");
    let mut withdrawn=config();
    withdrawn["models"][0]["requires"]=json!({"kind":"higher_plan"});
    s.event(begin);
    assert_eq!(s.reply("verify",json!({"config":withdrawn}))[0]["kind"],"error");
    let mut text_only=config();
    text_only["activeModel"]["supportsImages"]=json!(false);
    s.event(json!({"kind":"preflight","id":"picture","hasImages":true}));
    assert_eq!(s.reply("verify",json!({"config":text_only}))[0]["kind"],"error");
}

#[test]
fn overage_is_an_account_snapshot_and_disappears_on_loss_of_confirmation() {
    let mut s=Script::new();
    s.open("");
    for (flag,warning) in [(true,true),(true,false),(false,false),(true,true)] {
        let ops=s.reply("account",json!({"account":{
            "status":"ready","plan":{"kind":"chat"},
            "budget":{"usagePercentage":11.1,"paygEnabled":flag}
        }}));
        assert_eq!(ops[0],json!({"kind":"limits","windows":[{"label":"month","used":11.1,"resetsAt":null}],"overageEnabled":flag}));
        assert_eq!(ops.iter().any(|op|op["kind"]=="notice"),warning);
    }
    let empty=json!({"kind":"limits","windows":[]});
    for account in [json!({"status":"ready","plan":{"kind":"chat"},"budget":null}),
                    json!({"status":"unavailable"})] {
        assert_eq!(s.reply("budget",json!({"account":account}))[0],empty);
    }
    for key in ["budget","account"] {
        let ops=s.event(json!({"kind":"reply","key":key,"result":null,"error":{"message":"not connected"}}));
        assert_eq!(ops[0],empty);
        if key=="account" {assert_eq!(ops[1]["kind"],"error");}
    }
}
