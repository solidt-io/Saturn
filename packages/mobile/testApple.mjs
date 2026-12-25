// Run in a separate process. No real device, network or Apple account needed.
import { mock, expect } from "bun:test";
let handler, failOnce=true, onTap, onToken, saved, granted=false;
const subscriptions=new Set(), calls=[], routes=[];
const token="ab".repeat(32);
const id="01234567-89ab-cdef-0123-456789abcdef";
const machines={hub:{conn:"open",hello:{},pairing:{name:"hub"}},desk:{via:{hub:"hub",environment:"desk"},conn:"open",hello:{},pairing:{name:"desk"}}};
mock.module("expo",()=>({requireOptionalNativeModule:()=>null}));
mock.module("react-native",()=>({Platform:{OS:"ios"},AppState:{},PermissionsAndroid:{}}));
mock.module("expo-secure-store",()=>({getItemAsync:async()=>saved,setItemAsync:async(_,v)=>{saved=v;}}));
mock.module("expo-router",()=>({router:{push:r=>routes.push(r)}}));
mock.module("expo-notifications",()=>({
  setNotificationHandler:h=>{handler=h;},
  getLastNotificationResponse:()=>null,
  clearLastNotificationResponse:()=>{},
  addNotificationResponseReceivedListener:f=>{onTap=f;},
  addPushTokenListener:f=>{onToken=f;},
  requestPermissionsAsync:async()=>({granted}),
  getDevicePushTokenAsync:async()=>({type:"ios",data:token}),
}));
mock.module("./src/store.ts",()=>({
  subscribe:f=>{subscriptions.add(f);return ()=>subscriptions.delete(f);},
  getState:()=>({machines}),
  unpair:async()=>{},
  call:async(machine,method,params)=>{
    calls.push({machine,method,params});
    if(method==="push.resolve" && failOnce){ failOnce=false; throw new Error("offline"); }
    if(method==="push.resolve")return params.id===id?{hub:"unpaired",session:"test",environment:"desk"}:null;
    return null;
  },
}));
const {startPush,setPush,sendTest}=await import("./src/push.ts");
await startPush();
await expect(setPush({on:true})).rejects.toThrow("Allow");
expect(calls).toHaveLength(0);
granted=true;
await setPush({on:true});
await Bun.sleep(5);
expect(calls).toHaveLength(1);
expect(calls[0]).toMatchObject({machine:"hub",method:"push.register",params:{relay:true,previews:false,endpoint:"apns:"+token}});
await sendTest("hub");
expect(calls[1].method).toBe("push.test");
onToken({type:"ios",data:"cd".repeat(32)});
await Bun.sleep(5);
expect(calls.slice(2).map(c=>c.method)).toEqual(["push.unregister","push.register"]);
function tap(saturnRoute) {onTap({notification:{request:{content:{data:{saturnRoute}}}}});}
tap("https://example.com");
expect(routes).toHaveLength(0);
machines.hub.conn="closed";
tap(id);
expect(routes).toHaveLength(0);
machines.hub.conn="open";
for(const f of subscriptions)f();
await Bun.sleep(5);
expect(routes).toHaveLength(0);
machines.hub.hello={};
for(const f of subscriptions)f();
await Bun.sleep(5);
expect((await handler.handleNotification({request:{content:{data:{}}}})).shouldShowBanner).toBe(true);
expect(routes).toEqual([{pathname:"/session/[machine]/[id]",params:{machine:"desk",id:"test"}}]);
await setPush({on:false});
await Bun.sleep(5);
expect(calls.at(-1)).toMatchObject({method:"push.unregister",machine:"hub",params:{endpoint:"apns:"+"cd".repeat(32)}});
expect(JSON.parse(saved).sent).toEqual({});
