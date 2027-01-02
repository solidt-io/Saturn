const colors = ["#73cbd4","#eab25d","#bd96ec","#f08783","#8bc783","#88acff"];
export function AgentAvatar(p:{index:number}) {
  const index = ()=>Math.abs(p.index|0)%colors.length;
  return <svg class="agent-avatar" aria-hidden="true" viewBox="0 0 16 16" shape-rendering="crispEdges" fill={colors[index()]}>
    <path d="M4 4h8v1h2v7h-2v1H4v-1H2V5h2zM1 7h1v3H1zm13 0h1v3h-1zM4 14h8v2H4z"/>
    <path d={["M7 1h2v3H7z","M2 2h2v2H2zm10 0h2v2h-2z","M4 1h1v2h2v1H4zm7 0h1v3H9V3h2z","M5 2h6v2H5z","M2 1h1v1h1v2H2zm11 0h1v3h-2V2h1z","M6 1h4v3H6z"][index()]}/>
    <path fill="#192337" d="M4 6h8v5H4z"/>
    <path fill="#effaff" d={index()%2 ? "M5 8h2v1H5zm4 0h2v1H9z":"M6 7h1v3H6zm3 0h1v3H9z"}/>
    <path fill="#fff" opacity=".45" d="M4 4h8v1H4zM2 5h2v1H2z"/>
  </svg>;
}
