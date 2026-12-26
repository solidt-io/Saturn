// Adapted from T3 Code MessagesTimeline.logic and orchestrationTimingCopy (MIT, LICENSE-T3).
import type { ChatItem } from "@saturn/protocol";

export function duration(ms:number) {
  if (ms<1000) return Math.max(1,Math.round(ms))+"ms";
  if (ms<10000) return Math.round(ms/100)/10+"s";
  const total=Math.round(ms/1000);
  const h=Math.floor(total/3600), m=Math.floor(total%3600/60), s=total%60;
  return [h && h+"h", m && m+"m", s && s+"s"].filter(Boolean).join(" ");
}

export type Fold = {id:string; reply:string; entries:ChatItem[]; tools:number};
// Saturn's providers don't share run IDs. Only fold a complete, successful
// sequence bounded by a prompt and a final reply. Leave live work, failed
// tools, delegated tasks, images and notices individually accessible.
export function turnFolds(items:ChatItem[], busy:boolean, delegated:(id:string)=>boolean) {
  const starts=new Map<string,Fold>();
  const hidden=new Map<string,string>();
  let start=-1;
  for(let i=0;i<=items.length;i++){
    if(i<items.length && items[i].kind!=="user")continue;
    const previous=start;
    start=i;
    if(previous<0 || (i===items.length && busy) || i-previous<3 || items[i-1].kind!=="assistant")continue;
    const entries=items.slice(previous+1,i-1);
    if(entries.some(it=>it.kind==="notice" || it.kind==="tool" &&
      (it.status!=="done" || it.images?.length || delegated(it.id))))continue;
    const tools=entries.filter(it=>it.kind==="tool").length;
    if(!tools && !entries.some(it=>it.kind==="reasoning"))continue;
    const id=items[previous].id;
    starts.set(entries[0].id,{id,reply:items[i-1].id,entries,tools});
    for(const entry of entries)hidden.set(entry.id,id);
  }
  return {starts,hidden};
}
