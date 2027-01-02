import { AnnotationSurface } from "./AnnotationSurface.tsx";

export default function AnnotateImage(p: { url: string; name: string; save: (blob: Blob) => Promise<void>; close: () => void }) {
  return (
    <AnnotationSurface
      imageUrl={p.url}
      title={`Annotate ${p.name}`}
      storageKey={`attachment:${p.name}:${p.url}`}
      initialTool="pen"
      submitLabel="Apply to attachment"
      onClose={p.close}
      onSubmit={async ({ blob }) => {
        await p.save(blob);
      }}
    />
  );
}
