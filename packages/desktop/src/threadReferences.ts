import type { BoardTask, ForgeState, Session, TaskPr } from "@saturn/protocol";

type Link = { label:string; title:string; url?:string };
export function indexReferences(board:BoardTask[], forge:ForgeState|null) {
  const tasks=new Map<string,BoardTask[]>();
  for (const task of board) {
    for (const {sessionId} of task.subtasks) {
      if (!sessionId) continue;
      const list=tasks.get(sessionId)??[];
      if (!list.includes(task)) list.push(task);
      tasks.set(sessionId,list);
    }
  }
  const projects=new Map<string,string>();
  for (const repo of forge?.repos??[]) if(repo.projectId)
    projects.set(JSON.stringify([repo.forge,repo.name]),repo.projectId);
  const items=new Map<string,ForgeState["items"]>();
  for (const item of forge?.items??[]) {
    const project=projects.get(JSON.stringify([item.forge,item.repo]));
    if (!project)continue;
    const list=items.get(project)??[];
    list.push(item);
    items.set(project,list);
  }
  return (s:Pick<Session,"projectId"|"id"|"branch"|"prompt"|"repo">,multi:boolean)=>{
    const linked=tasks.get(s.id)??[];
    const issues:Link[]=linked.map(task=>({label:task.id,title:task.title+" · "+task.column}));
    let pr:TaskPr|undefined=linked.find(task=>task.pr)?.pr??undefined;
    for(const item of items.get(s.projectId)??[]) {
      if(multi && item.repo.split("/").at(-1)!==s.repo)continue;
      if(item.kind==="issue") {
        if(item.url && (s.prompt?.includes("\n"+item.url+"\n") || s.branch?.startsWith("issue-"+item.number+"-")))
          issues.push({label:"#"+item.number,title:item.title,url:item.url});
      } else if(!pr && item.branch && item.branch===s.branch && !item.fork) pr=item;
    }
    return {issues,pr};
  };
}
