import {extname,join} from "node:path";
import {execFile} from "node:child_process";

const servers:Record<string,string[]>={
  tex:["texlab","tex"],nix:["nil","nix"],lua:["lua-language-server","lua"],
  ts:["typescript-language-server","typescript","--stdio"],tsx:["typescript-language-server","typescriptreact","--stdio"],
  js:["typescript-language-server","javascript","--stdio"],jsx:["typescript-language-server","javascriptreact","--stdio"],
  py:["ruff","python","server"],rs:["rust-analyzer","rust"],
  json:["vscode-json-language-server","json","--stdio"],yaml:["yaml-language-server","yaml","--stdio"],yml:["yaml-language-server","yaml","--stdio"],
};

export function checkFile(cwd:string,file:string,text:string) {
  const cmd=servers[extname(file).slice(1).toLowerCase()];
  if (!cmd) throw new Error("No language server configured for this file type");
  const [server,language,...args]=cmd;
  const executable=Bun.which(server);
  if (!executable || !Bun.which("nvim")) throw new Error("Check requires Neovim and "+server+" on PATH");
  return new Promise<{server:string;issues:{line:number;message:string}[]}>((resolve,reject)=>{
    const child=execFile("nvim",["--headless","-u","NONE","-i","NONE","-n","--noplugin","-l",join(import.meta.dir,"diagnostics.lua")],
      {cwd,timeout:14000,maxBuffer:2_000_000},(err,out,stderr)=>{
        if(err) return reject(new Error(server+" · "+(stderr.trim() || err.message).slice(0,400)));
        try{
          const data=JSON.parse(out);
          if(data.error) reject(new Error(server+" · "+data.error));
          else resolve({server,issues:data.issues});
        }catch {reject(new Error(server+" did not return diagnostics"));}
      });
    child.stdin?.on("error",reject);
    child.stdin?.end(JSON.stringify({file,text,language,cmd:[executable,...args]}));
  });
}
