import { onCleanup } from "solid-js";
import { browser, currentTarget, describe, pageAddress, review, setReview } from "../browser.ts";
import { AnnotationSurface } from "./AnnotationSurface.tsx";
import type { RegionComment } from "../t3/annotationMarks.ts";

type Selection = NonNullable<ReturnType<typeof review>>;

export function BrowserReview(p: { selection: Selection; attach: (file: File, text: string) => Promise<boolean> }) {
  const item = p.selection;
  const url = URL.createObjectURL(item.screenshot);
  onCleanup(() => URL.revokeObjectURL(url));
  const page = pageAddress(item.picks[0]?.url ?? browser.url);

  const initialComments: RegionComment[] = item.picks.map((pick, i) => ({
    id: i + 1,
    box: { x: pick.rect[0], y: pick.rect[1], width: pick.rect[2], height: pick.rect[3] },
    note: "",
    selector: pick.selector,
    html: pick.html,
    css: pick.css,
    url: pick.url,
    title: pick.title,
  }));

  return (
    <AnnotationSurface
      imageUrl={url}
      title={item.desktop ? "Annotate screenshot" : `Annotate ${page}`}
      initialTool={item.picks.length ? "comment" : "pen"}
      initialComments={initialComments}
      showMetadataToggle={!item.desktop}
      metadataDefault={!item.desktop}
      submitLabel="Add to draft"
      onClose={() => setReview(undefined)}
      onSubmit={async ({ blob, comments, generalNote, includeMetadata }) => {
        if (review() !== item || !currentTarget(item.target)) return;
        const blocks: string[] = [];
        if (!item.desktop) blocks.push(includeMetadata ? `Page feedback on ${page}` : "Page feedback");
        if (generalNote) blocks.push(generalNote);
        comments.forEach((c, idx) => {
          const pick = item.picks[idx];
          const meta = includeMetadata && pick ? `\n${describe(pick).chat}` : "";
          blocks.push(`#${idx + 1} ${(c.note || "").trim()}${meta}`.trim());
        });
        const text = blocks.filter(Boolean).join("\n\n");
        const ok = await p.attach(new File([blob], item.desktop ? "screenshot.png" : "page-feedback.png", { type: "image/png" }), text);
        if (!ok) throw new Error("Could not attach the annotated image. Check the image limit and try again.");
        setReview(undefined);
      }}
    />
  );
}
