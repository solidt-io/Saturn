// Adapted from T3 Code ImageAnnotationOverlay (MIT, LICENSE-T3).
import {For,Show,createSignal,onMount,onCleanup} from "solid-js";
import {Portal} from "solid-js/web";
import {addStrokePoint,arrowPath,openStrokePath,startStroke,type PreviewAnnotationPoint as Point} from "../t3/annotationStroke.ts";
import {toast} from "../state.ts";

const tools=["Draw","Arrow","Text","Erase"] as const;
type Tool=typeof tools[number];
type Ink={color:string;width:number;path:string};
type Label={color:string;width:number;text:string;point:Point};
type Mark=Ink|Label;

export default function AnnotateImage(p:{url:string;name:string;save:(blob:Blob)=>Promise<void>;close:()=>void}){
  let canvas!:HTMLCanvasElement;
  let dialog!:HTMLDialogElement;
  const image=new Image();
  const [tool,setTool]=createSignal<Tool>("Draw");
  const [color,setColor]=createSignal("#ef4444");
  const [label,setLabel]=createSignal("");
  const [ready,setReady]=createSignal(false);
  const [busy,setBusy]=createSignal(false);
  const [history,setHistory]=createSignal<Mark[][]>([[]]);
  const [index,setIndex]=createSignal(0);
  const marks=()=>history()[index()];
  let active:{pointer:number;geometry:ReturnType<typeof startStroke>;paths:string[];width:number;tool:"Draw"|"Arrow"}|undefined;
  const ctx=()=>canvas.getContext("2d")!;
  function paint(extra?:Mark){
    const g=ctx();
    g.clearRect(0,0,canvas.width,canvas.height);
    g.drawImage(image,0,0);
    g.lineCap="round";
    g.lineJoin="round";
    for(const mark of extra?[...marks(),extra]:marks()){
      g.lineWidth=mark.width;
      g.strokeStyle=mark.color;
      if("path" in mark)g.stroke(new Path2D(mark.path));
      else{
        g.font="600 "+mark.width*5+"px system-ui";
        g.strokeStyle=mark.color==="#000000"?"#fffd":"#0009";
        g.fillStyle=mark.color;
        g.strokeText(mark.text,mark.point.x,mark.point.y);
        g.fillText(mark.text,mark.point.x,mark.point.y);
      }
    }
  }
  function commit(value:Mark[]){
    const next=[...history().slice(0,index()+1),value].slice(-100);
    setHistory(next);
    setIndex(next.length-1);
    paint();
  }
  function step(n:number){
    if(!ready()||busy())return;
    setIndex(i=>Math.max(0,Math.min(history().length-1,i+n)));
    paint();
  }
  function point(e:PointerEvent){
    const rect=canvas.getBoundingClientRect();
    return {x:(e.clientX-rect.left)*canvas.width/rect.width,y:(e.clientY-rect.top)*canvas.height/rect.height};
  }
  function start(e:PointerEvent){
    if(!ready()||busy()||active||e.button!==0)return;
    const at=point(e),mode=tool(),width=4*canvas.width/canvas.getBoundingClientRect().width;
    if(mode==="Text"){
      if(!label().trim())return toast("Type a label before placing it.");
      commit([...marks(),{color:color(),width,text:label(),point:at}]);
      return;
    }
    if(mode==="Erase"){
      const g=ctx();
      const hit=marks().findLastIndex(m=>{
        if("path" in m){
          g.lineWidth=m.width+width*2;
          return g.isPointInStroke(new Path2D(m.path),at.x,at.y);
        }
        g.font="600 "+m.width*5+"px system-ui";
        return at.x>=m.point.x && at.x<=m.point.x+g.measureText(m.text).width &&
          at.y>=m.point.y-m.width*5 && at.y<=m.point.y+m.width;
      });
      if(hit>=0)commit(marks().filter((_,i)=>i!==hit));
      return;
    }
    canvas.setPointerCapture(e.pointerId);
    active={pointer:e.pointerId,geometry:startStroke(at),paths:[],width,tool:mode};
  }
  function move(e:PointerEvent,finish=false){
    if(active?.pointer!==e.pointerId)return;
    const {geometry,paths,width,tool}=active;
    const to=point(e);
    const full=addStrokePoint(geometry,to);
    if(full)paths.push(full);
    const path=tool==="Arrow"?arrowPath(geometry.points[0],to,width,canvas):[...paths,openStrokePath(geometry)].join(" ");
    if(finish)active=undefined;
    if(!path)return paint();
    const mark={path,width,color:color()};
    if(finish)commit([...marks(),mark]);
    else paint(mark);
  }
  async function save(){
    if(!ready()||busy()||active)return;
    setBusy(true);
    try{
      const blob=await new Promise<Blob|null>(resolve=>canvas.toBlob(resolve,"image/png"));
      if(!blob)throw Error("Image encoding failed");
      await p.save(blob);
      p.close();
    }catch(error){toast(String(error),"error");}
    finally{setBusy(false);}
  }
  onMount(()=>{
    dialog.showModal();
    image.onload=()=>{
      canvas.width=image.naturalWidth;
      canvas.height=image.naturalHeight;
      paint();
      setReady(true);
    };
    image.onerror=()=>{toast("Could not open the image.","error");p.close();};
    image.src=p.url;
    onCleanup(()=>{image.onload=image.onerror=null;dialog.close();});
  });
  return <Portal><dialog class="image-annotator" ref={dialog} aria-label="Annotate image" onCancel={e=>{e.preventDefault();if(!busy())p.close();}}
    onKeyDown={e=>{
      e.stopPropagation();
      if(e.target instanceof HTMLInputElement || e.isComposing)return;
      if((e.ctrlKey||e.metaKey) && e.key.toLowerCase()==="z"){e.preventDefault();step(e.shiftKey?1:-1);return;}
      if(e.ctrlKey||e.altKey||e.metaKey)return;
      const next=tools.find(t=>t[0].toLowerCase()===e.key.toLowerCase());
      if(next)setTool(next);
    }}>
    <div class="annotate-tools" role="toolbar" aria-label="Markup">
      <For each={tools}>{t=><button type="button" aria-pressed={tool()===t} onClick={()=>setTool(t)}>{t}</button>}</For>
      <Show when={tool()==="Text"}><input aria-label="Label text" value={label()} onInput={e=>setLabel(e.currentTarget.value)} placeholder="Type then click to place" maxLength={250}/></Show>
      <input type="color" aria-label="Ink color" value={color()} onInput={e=>setColor(e.currentTarget.value)}/>
      <button disabled={!index()} onClick={()=>step(-1)}>Undo</button>
      <button disabled={index()+1>=history().length} onClick={()=>step(1)}>Redo</button>
    </div>
    <canvas ref={canvas} aria-label={p.name} onPointerDown={start} onPointerMove={e=>move(e)} onPointerUp={e=>move(e,true)}
      onPointerCancel={()=>{active=undefined;paint();}}/>
    <div class="annotate-tools"><button disabled={busy()} onClick={p.close}>Cancel</button>
      <button class="btn primary" disabled={!ready() || busy() || !index()} onClick={()=>void save()}>Apply to attachment</button></div>
  </dialog></Portal>;
}
