import { For, Show, createMemo, createSignal } from "solid-js";
import type { Prediction } from "../quota.ts";
import { until } from "../format.ts";
import "./quota.css";

const hour = 3600000;
const clock = (at:number) => new Date(at).toLocaleTimeString("en-GB",{hour:"2-digit",minute:"2-digit"});
const stamp = (at:number) => new Date(at).toLocaleDateString("en-GB",{weekday:"short"})+" "+clock(at);
const percent = (n:number) => Math.round(n)+"%";
const pace = (r:Prediction) => r.rate == null ? "—" : r.rate.toFixed(2)+" pp/h";
const risk = (r:Prediction) => !r.stale && (!r.remaining || !!r.emptyAt);

function Timeline(p:{row: Prediction}) {
  const r = p.row;
  const from = r.history[0]?.at ?? r.at;
  const end = r.reset ?? Math.max(r.at + hour, Math.min(r.at + 24*hour, r.emptyAt ?? r.at + 4*hour));
  const span = Math.max(1,end-from);
  const x = (t:number) => 42 + (t-from)/span*802;
  const y = (v:number) => 166 - v*1.48;
  const line = r.history.map((s,i) => (i?"L":"M")+x(s.at)+","+y(s.remaining)).join(" ");
  const projection = (t:number) => Math.max(0,r.remaining - (r.rate ?? 0)*(t-r.at)/hour);
  const [cursor,setCursor] = createSignal<number|null>(null);
  const point = createMemo(() => {
    const t = cursor();
    if (t == null) return;
    if (t>r.at) return {at:t,remaining:projection(t),label:"Projected"};
    const s = r.history.reduce((a,b) => Math.abs(a.at-t)<Math.abs(b.at-t)?a:b);
    return {...s,label:"Measured"};
  });
  const stop = Math.min(end,r.emptyAt ?? end);
  return (
    <div class="q-plot">
      <svg viewBox="0 0 860 198" role="img" aria-label="Remaining quota forecast"
        onPointerMove={e=>{
          const rect=e.currentTarget.getBoundingClientRect();
          setCursor(from + Math.max(0,Math.min(1,((e.clientX-rect.left)/rect.width*860-42)/802))*span);
        }} onPointerLeave={()=>setCursor(null)}>
        <For each={[0,25,50,75,100]}>{v=><>
          <line x1="42" x2="844" y1={y(v)} y2={y(v)} class="limit-grid"/>
          <text x="34" y={y(v)+4} text-anchor="end">{v}%</text>
        </>}</For>
        <For each={[0,1,2,3,4,5,6]}>{i=>{
          const t=from+span*i/6;
          return <>
            <line x1={x(t)} x2={x(t)} y1="18" y2="166" class="limit-grid"/>
            <text x={x(t)} y="186" text-anchor={i===0?"start":i===6?"end":"middle"}>{span>24*hour?stamp(t):clock(t)}</text>
          </>;
        }}</For>
        <path d={line+" L"+x(r.at)+",166 L42,166 Z"} fill="var(--q-data)" opacity=".12"/>
        <path d={line} stroke="var(--q-data)" fill="none" stroke-width="2.4"/>
        <line x1={x(r.at)} x2={x(r.at)} y1="18" y2="166" stroke="var(--sec)" stroke-dasharray="3 4"/>
        <path d={"M"+x(r.at)+","+y(r.remaining)+" L"+x(stop)+","+y(projection(stop))+" H844"} stroke="var(--q-trend)" stroke-dasharray="6 4" stroke-width="2.4" fill="none"/>
        <circle cx={x(r.at)} cy={y(r.remaining)} r="4" fill="var(--q-data)"/>
        <Show when={r.emptyAt && r.emptyAt<=end}>
          <line x1={x(stop)} x2={x(stop)} y1="34" y2="166" stroke="var(--red)" stroke-dasharray="3 3"/>
          <circle cx={x(stop)} cy="166" r="4" fill="var(--red)"/>
          <text x={Math.max(108,Math.min(775,x(stop)))} y="29" text-anchor="middle" style={{fill:"var(--red)"}}>Empty · {clock(stop)}</text>
        </Show>
        <Show when={point()}>{s=><>
          <line x1={x(s().at)} x2={x(s().at)} y1="14" y2="166" stroke="var(--text)" />
          <circle cx={x(s().at)} cy={y(s().remaining)} r="4" fill="var(--text)"/>
        </>}</Show>
      </svg>
      <Show when={point()}>{s=><div class="q-tip" style={{left:x(s().at)>450?"5%":"auto",right:x(s().at)>450?"auto":"3%"}}>
        {stamp(s().at)} · {s().label} · {s().remaining.toFixed(1)}% left
      </div>}</Show>
    </div>
  );
}

export function QuotaPanel(p:{rows:Prediction[]}) {
  const [picked,select]=createSignal("");
  const current=()=>p.rows.find(r=>r.key===picked()) ?? p.rows[0];
  return <Show when={current()}>{r=><section class="quota-monitor">
    <article class="q-panel">
      <header><b>{r().plan.label} · {r().label}</b>
        <span class="q-badge" classList={{danger:risk(r())}}>{r().status}</span>
        <small>{r().plan.source} · Updated {clock(r().at)}</small>
      </header>
      <div class="q-stats">
        <div>Remaining<strong>{percent(r().remaining)}</strong></div>
        <div>Consumption<strong>{pace(r())}</strong></div>
        <div>{r().emptyAt ? "Projected empty" : "Left at reset"}<strong classList={{danger:risk(r())}}>
          {r().emptyAt ? stamp(r().emptyAt!) : r().atReset == null ? "—" : percent(r().atReset!)}
        </strong></div>
        <div>Resets<strong>{r().reset ? stamp(r().reset!) : "Unknown"}</strong></div>
      </div>
      <Show when={r().rate!=null && r().remaining>0} fallback={<p class="hint">
        {r().stale?"Refresh usage to get a current reading.":!r().remaining?"No quota left in this window.":"Forecast needs at least 15 minutes of readings. Saturn collects them while the app is open."}
      </p>}>
        <Show keyed when={r()}>{row=><Timeline row={row}/>}</Show>
        <Show when={r().status==="At risk" && r().sustainable!=null}>
          <div class="q-advice">
            <b>{until(r().reset!, r().emptyAt!)} short of reset</b>
            <span>To last until reset, average {r().sustainable!.toFixed(2)} pp/h or less ({Math.ceil(100*(1-r().sustainable!/r().rate!))}% slower).</span>
          </div>
        </Show>
        <footer><span>Measured</span><span>Projected</span>
          <small>{r().history.length} readings · Pace over {Number(r().hours.toFixed(2))}h · pp/h = percentage points per hour</small>
        </footer>
      </Show>
    </article>
    <div class="q-panel q-table">
      <table aria-label="All quota windows"><thead><tr><th>Plan</th><th>Window</th><th>Remaining</th><th>Rate</th><th>Reset in</th><th>Forecast</th></tr></thead>
        <tbody><For each={p.rows}>{row=><tr classList={{selected:row.key===r().key}} onClick={()=>select(row.key)}>
          <td><button aria-pressed={row.key===r().key} aria-label={row.plan.label+" "+row.label} title={row.plan.source}>{row.plan.label}</button></td>
          <td>{row.label}</td><td><div class="q-bar"><i style={{width:row.remaining+"%",background:risk(row)?"var(--red)":"var(--q-data)"}}/></div>{percent(row.remaining)}</td>
          <td>{pace(row)}</td><td>{row.reset && row.reset>Date.now()?until(row.reset):"—"}</td>
          <td classList={{danger:risk(row)}}>{row.status==="At risk"?"Empty "+stamp(row.emptyAt!):row.status}</td>
        </tr>}</For></tbody>
      </table>
    </div>
  </section>}</Show>;
}
