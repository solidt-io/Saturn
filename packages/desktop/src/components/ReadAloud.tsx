import {createSignal,onCleanup,Show} from "solid-js";
import {Icon} from "../ui/Icon.tsx";
import {toast} from "../state.ts";
import {splitReadAloudSpans} from "../t3/speech.ts";

const synth=window.speechSynthesis;
const localVoices=()=>synth?.getVoices().filter(v=>v.localService)??[];
const [voices,refresh]=createSignal(localVoices());
synth?.addEventListener?.("voiceschanged",()=>refresh(localVoices()));
const [playing,setPlaying]=createSignal<symbol>();
const [speed,setSpeed]=createSignal(1);
const [paused,setPaused]=createSignal(false);

function stop(){
  setPlaying(undefined);
  setPaused(false);
  synth.cancel();
  if(synth.paused)synth.resume();
}

export function ReadAloud(){
  const id=Symbol();
  const active=()=>playing()===id;
  let generation=0;
  let position=0;
  let parts:ReturnType<typeof splitReadAloudSpans>=[];
  function speak(){
    if(!active())return;
    if(position>=parts.length){stop();return;}
    const voice=voices().find(v=>v.default)??voices()[0];
    if(!voice){stop();toast("No local voice available.","error");return;}
    const ticket=++generation;
    const utterance=new SpeechSynthesisUtterance(parts[position].text);
    utterance.voice=voice;
    utterance.lang=voice.lang;
    utterance.rate=speed();
    utterance.onend=()=>{if(active() && generation===ticket){position++;speak();}};
    utterance.onerror=()=>{if(active() && generation===ticket){stop();toast("Could not read the response.","error");}};
    synth.speak(utterance);
  }
  function start(button:HTMLElement){
    const body=button.closest(".chat-assistant")?.querySelector(".md")?.cloneNode(true) as HTMLElement|undefined;
    if(!body)return;
    for(const node of body.querySelectorAll("button,pre,.code-frame,.diagram-frame,svg,.katex-html"))node.remove();
    for(const node of body.querySelectorAll("p,li,br,td,th,div"))node.after("\n");
    parts=splitReadAloudSpans(body.textContent??"",220);
    if(!parts.length){toast("No prose to read in this reply.","info");return;}
    if(playing())stop();
    position=0;
    setPlaying(id);
    speak();
  }
  onCleanup(()=>{if(active())stop();});
  return <Show when={voices().length}>
    <Show when={active()} fallback={<button class="icon-btn" title="Read aloud" aria-label="Read aloud" onClick={e=>start(e.currentTarget)}><Icon name="volume" size={14}/></button>}>
      <button class="linkish" onClick={()=>{if(paused())synth.resume();else synth.pause();setPaused(!paused());}}>{paused()?"Resume":"Pause"}</button>
      <select aria-label="Read aloud speed" value={speed()} onChange={e=>{
        setSpeed(Number(e.currentTarget.value));
        generation++;
        stop();
        setPlaying(id);
        speak();
      }}>{[0.75,1,1.25,1.5].map(rate=><option value={rate}>{rate}×</option>)}</select>
      <button class="icon-btn" aria-label="Stop reading" title="Stop reading" onClick={stop}><Icon name="stop" size={14}/></button>
    </Show>
  </Show>;
}
