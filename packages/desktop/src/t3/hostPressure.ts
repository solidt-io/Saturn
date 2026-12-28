// Adapted from T3 Code resourceTelemetry and SidebarThreadHostPressure (MIT, LICENSE-T3).
import type {MachineStats} from "@saturn/protocol";
import {gb} from "@saturn/protocol/format";
type Pressure=MachineStats["pressure"];
export function pressureWarning(p:Pressure){
  if(!p)return "";
  return [p.memory && "Low available memory",p.cpu && "CPU overloaded",p.io && "I/O stalled",p.disk && "Low disk space"].filter(Boolean).join(" · ");
}
export function threadPressure(p:Pressure,id:string){
  if(!p || (!p.memory && !p.cpu))return "";
  const row=p.threads.find(t=>t.sessionId===id);
  if(!row)return "";
  return p.memory ? gb(row.rss)+" resident memory while this machine is low on memory" :
    Math.round(row.cpu)+"% CPU across this session’s processes while the machine is overloaded";
}
