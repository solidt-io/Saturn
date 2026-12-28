export function patchLines(patch:string, newFile:boolean) {
  let old=0, next=newFile?1:0;
  return patch.replace(/\n$/,"").split("\n").map(text=>{
    const header = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(text);
    if(header) {
      old=Number(header[1]);
      next=Number(header[2]);
    } else if(old || next) {
      if(text.startsWith("-")) return {text, line:old++, kind:"removed"};
      if(text.startsWith("+")) return {text, line:next++, kind:"added"};
      if(text.startsWith(" ")) {return {text,line:next++,oldLine:old++,kind:"context"};}
    }
    return {text,line:0,kind:"muted"};
  });
}

export type PatchLine=ReturnType<typeof patchLines>[number];
type Pair={left?:PatchLine;right?:PatchLine;header?:PatchLine};
export function splitPatch(lines:PatchLine[]) {
  const pairs:Pair[]=[];
  for(let i=0;i<lines.length;){
    const row=lines[i]!;
    if(row.kind==="muted") {pairs.push({header:row}); i++; continue;}
    if(row.kind==="context") {
      pairs.push({left:{...row,line:row.oldLine!},right:row});
      i++;
      continue;
    }
    const start=i;
    while(lines[i]?.kind==="removed")i++;
    const middle=i;
    while(lines[i]?.kind==="added")i++;
    for(let n=0;n<Math.max(middle-start,i-middle);n++)
      pairs.push({left:start+n<middle?lines[start+n]:undefined,right:middle+n<i?lines[middle+n]:undefined});
  }
  return pairs;
}

export function reviewQuote(path:string,lines:PatchLine[],a:PatchLine,b:PatchLine) {
  const start=lines.indexOf(a), end=lines.indexOf(b);
  if(start<0 || end<0)return;
  const rows=lines.slice(Math.min(start,end),Math.max(start,end)+1);
  if(rows.some(r=>!r.line))return;
  const first=rows[0]!, last=rows.at(-1)!;
  const removed=first.kind==="removed";
  if(removed!==(last.kind==="removed"))return;
  const ref=first.line+(first===last?"":"-"+last.line)+(removed?" (removed)":"");
  return path+":"+ref+"\n"+rows.filter(r=>(r.kind==="removed")===removed).map(r=>"> "+r.text.slice(1)).join("\n")+"\n";
}
