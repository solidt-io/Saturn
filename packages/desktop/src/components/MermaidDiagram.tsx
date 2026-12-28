// Adapted from T3 Code (MIT, see LICENSE-T3).
import DOMPurify from "dompurify";
import type { DiagramType, MathResolver } from "pele/lazy";
import {createEffect,createSignal,onCleanup,Show} from "solid-js";
import {zoom} from "./Images.tsx";
import {CodeBlock} from "./CodeBlock.tsx";
import {CopyText} from "./Markdown.tsx";

type Pele = typeof import("pele/lazy");
type PeleLoad = { readonly status: "loaded"; readonly pele: Pele } | { readonly status: "failed" };

let coreLoad: Promise<PeleLoad> | null = null;
// Each diagram type is its own chunk, so a chat with one flowchart loads only
// the flowchart parser and layout.
const diagramLoads = new Map<DiagramType, Promise<PeleLoad>>();

function loadCore(): Promise<PeleLoad> {
  coreLoad ??= import("pele/lazy").then(
    (pele): PeleLoad => ({ status: "loaded", pele }),
    (): PeleLoad => ({ status: "failed" }),
  );
  return coreLoad;
}

function loadDiagramType(pele: Pele, type: DiagramType): Promise<PeleLoad> {
  let load = diagramLoads.get(type);
  if (!load) {
    load = pele.load(type).then(
      (): PeleLoad => ({ status: "loaded", pele }),
      (): PeleLoad => ({ status: "failed" }),
    );
    diagramLoads.set(type, load);
  }
  return load;
}

function detectDiagramType(pele: Pele, source: string): DiagramType | null {
  try {
    return pele.detectType(source);
  } catch {
    return null;
  }
}

let mathLoad: Promise<MathResolver | null> | null = null;

// Pele has no typesetter, so $$...$$ labels go through the KaTeX the chat
// already uses for math. It only loads for diagrams that contain math.
function loadMath(): Promise<MathResolver | null> {
  mathLoad ??= import("katex").then(
    ({ default: katex }) => {
      const typeset = new Map<string, ReturnType<MathResolver>>();
      let probe: HTMLDivElement | null = null;
      // Pele calls this on every layout, including resizes.
      return (tex, size) => {
        const key = `${size}:${tex}`;
        if (typeset.has(key)) return typeset.get(key);
        let markup: ReturnType<MathResolver> = null;
        try {
          if (!probe) {
            probe = document.createElement("div");
            probe.style.cssText =
              "position:absolute;left:-9999px;visibility:hidden;display:inline-block;white-space:nowrap";
            document.body.append(probe);
          }
          probe.style.fontSize = `${size}px`;
          probe.innerHTML = katex.renderToString(tex, {
            displayMode: true,
            output: "mathml",
            throwOnError: true,
            // No \href, \url, \htmlClass, or other commands that emit active HTML.
            trust: false,
            strict: "ignore",
            maxSize: 20,
            maxExpand: 1000,
          });
          const expression = probe.querySelector("math");
          // The annotation repeats the TeX source; the sanitizer would keep its text.
          expression?.querySelector("annotation")?.remove();
          if (expression) {
            const { width, height } = expression.getBoundingClientRect();
            markup = { html: expression.outerHTML, width, height };
          }
        } catch {
          // Unsupported TeX stays readable as its source.
        }
        typeset.set(key, markup);
        return markup;
      };
    },
    () => null,
  );
  return mathLoad;
}

// MathML element types KaTeX emits, without annotation (the resolver removes it),
// semantics (only a wrapper, so its content is kept), and mglyph (an image).
const KATEX_MATHML_TAGS = new Set([
  "math",
  "menclose",
  "mfrac",
  "mi",
  "mlabeledtr",
  "mn",
  "mo",
  "mover",
  "mpadded",
  "mphantom",
  "mroot",
  "mrow",
  "mspace",
  "msqrt",
  "mstyle",
  "msub",
  "msubsup",
  "msup",
  "mtable",
  "mtd",
  "mtext",
  "mtr",
  "munder",
  "munderover",
]);
// Presentation attributes KaTeX sets on those elements. The profiles already
// cover class, style, width, height, display, and xmlns.
const KATEX_MATHML_ATTRIBUTES = new Set([
  "accent",
  "accentunder",
  "columnalign",
  "columnlines",
  "columnspacing",
  "depth",
  "displaystyle",
  "fence",
  "largeop",
  "linebreak",
  "linethickness",
  "lspace",
  "mathbackground",
  "mathcolor",
  "mathsize",
  "mathvariant",
  "maxsize",
  "minsize",
  "notation",
  "rowlines",
  "rowspacing",
  "rspace",
  "scriptlevel",
  "separator",
  "stretchy",
  "voffset",
]);

let purifier: ReturnType<typeof DOMPurify> | null = null;

// Diagrams can come from untrusted PR descriptions. Pele escapes labels and
// links and images are off, so this is defense in depth against anything that
// could navigate, run script, or fetch remote content.
function sanitizeDiagramSvg(svg: string): Node {
  purifier ??= DOMPurify(window);
  return purifier.sanitize(svg, {
    FORBID_ATTR: ["href", "xlink:href", "src", "srcset"],
    FORBID_TAGS: ["a", "image", "foreignObject", "style"],
    USE_PROFILES: { svg: true, svgFilters: true },
    RETURN_DOM_FRAGMENT: true,
  }) ?? document.createDocumentFragment();
}

// Pele puts MathML labels in a <foreignObject> with an HTML <div> around them.
function sanitizeMathDiagramSvg(svg: string): Node {
  purifier ??= DOMPurify(window);
  return purifier.sanitize(svg, {
    // DOMPurify still only accepts <math> under an HTML parent and checks every
    // MathML child's namespace.
    ADD_TAGS: ["foreignObject", ...KATEX_MATHML_TAGS],
    ADD_ATTR: (attribute, tagName) =>
      KATEX_MATHML_TAGS.has(tagName) && KATEX_MATHML_ATTRIBUTES.has(attribute),
    HTML_INTEGRATION_POINTS: { foreignobject: true },
    FORBID_ATTR: ["href", "xlink:href", "src", "srcset"],
    FORBID_TAGS: ["a", "img", "image", "script", "style"],
    USE_PROFILES: { svg: true, svgFilters: true, html: true },
    RETURN_DOM_FRAGMENT: true,
  }) ?? document.createDocumentFragment();
}

// Pele colors diagrams through these, which a standalone image cannot inherit.
const PELE_COLOR_VARIABLES = [
  "--pele-bg",
  "--pele-fg",
  "--pele-muted",
  "--pele-line",
  "--pele-surface",
  "--pele-surface-alt",
  "--pele-border",
  "--pele-accent",
  "--pele-critical",
  ...Array.from({ length: 8 }, (_, index) => `--pele-series-${index + 1}`),
];

let expandedImageUrl: string | null = null;

/**
 * A blob URL, unlike a data URL, passes the desktop connect-src policy that media
 * save and copy actions fetch through.
 */
function diagramImageUrl(svg: SVGSVGElement): string {
  const element = svg.cloneNode(true) as SVGSVGElement;
  const computed = getComputedStyle(svg);
  for (const name of PELE_COLOR_VARIABLES) {
    const value = computed.getPropertyValue(name).trim();
    if (value) element.style.setProperty(name, value);
  }
  element.style.maxWidth = "none";
  element.style.backgroundColor = getComputedStyle(document.body).backgroundColor;
  if (expandedImageUrl) URL.revokeObjectURL(expandedImageUrl);
  expandedImageUrl = URL.createObjectURL(
    new Blob([new XMLSerializer().serializeToString(element)], { type: "image/svg+xml" }),
  );
  return expandedImageUrl;
}

export default function MermaidDiagram(p:{source:string}){
  let container!:HTMLDivElement;
  const [source,setSource]=createSignal(false);
  const [error,setError]=createSignal("");
  const [ready,setReady]=createSignal(false);
  const [retry,setRetry]=createSignal(0);
  createEffect(()=>{
    retry();
    const text=p.source.trim();
    let disposed=false;
    let destroy:(()=>void)|undefined;
    onCleanup(()=>{disposed=true;destroy?.();});
    setReady(false);
    setError("");
    const render=async()=>{
      if(text.length>100000)throw Error("Diagram exceeds the preview limit");
      const core=await loadCore();
      if(core.status==="failed"){coreLoad=null;throw Error("Could not load the diagram renderer");}
      const type=detectDiagramType(core.pele,text);
      if(!type)throw Error("Unknown or incomplete diagram");
      const load=await loadDiagramType(core.pele,type);
      if(load.status==="failed"){diagramLoads.delete(type);throw Error("Could not load the diagram type");}
      const math=text.includes("$$")?await loadMath():null;
      if(disposed)return;
      const mounted=load.pele.mount(container,text,{
        links:false,images:false,zoom:false,autoDirection:false,
        ...(math?{math,sanitize:sanitizeMathDiagramSvg}:{sanitize:sanitizeDiagramSvg}),
        onRender:()=>{setReady(true);setError("");},
        onError:e=>setError(e instanceof Error?e.message:"Unable to render diagram"),
      });
      destroy=()=>mounted.destroy();
    };
    const timer=setTimeout(()=>void render().catch(e=>{if(!disposed)setError(String(e));}),120);
    onCleanup(()=>clearTimeout(timer));
  });
  return <section class="diagram-frame code-frame" data-markdown-mermaid="" data-markdown-copy={"```mermaid\n"+p.source+"\n```"}>
    <div class="code-head"><span>Mermaid</span><span class="grow"/>
      <Show when={error()}><button onClick={()=>setRetry(n=>n+1)}>Retry</button></Show>
      <Show when={ready() && !source()}><button onClick={()=>{
        const svg=container.querySelector("svg");
        if(svg)zoom(diagramImageUrl(svg));
      }}>Expand</button></Show>
      <button onClick={()=>setSource(v=>!v)}>{source()?"Diagram":"Source"}</button>
      <CopyText label="Copy diagram source" text={p.source}/>
    </div>
    <div class="sat-diagram" ref={container} hidden={!!error() || source()}/>
    <Show when={error() && !source()}><div class="muted" role="status">{error()}</div></Show>
    <Show when={error() || source()}><CodeBlock lang="mermaid" text={p.source}/></Show>
  </section>;
}
