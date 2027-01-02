# Project design in Rune

The bundled [Design canvas package](../packages/rune/design/plugin.toml) contributes the desktop view, design actions and MCP tools. The project's machine owns the published document, proposals and history. The [desktop](../prototypes/rune/src/design.rs) and [tablet](../clients/mobile/src/review.rs) use a shared [document model and renderer](../clients/design/src/). Each client keeps its own unpublished edits in memory. Save before quitting.

For side-by-side comparison, feedback and browser-sized previews, see [Review with Artifacts](rune-artifacts.md). Use **Export Artifacts** to save an offline HTML copy. Open **Import variant** from a clean design to bring a chosen version back as a local draft.

**Artifact** in the session toolbar opens the same editor as a dock beside the current chat. **Browser** and **Artifact** are alternative dock modes, so switching between them does not open a second editor window. **Design canvas** remains available as the full-page editor. Closing Artifact returns to the chat without closing the session.

## Working on a design

1. Open **Design** and choose the project. Its published revision appears next to **Save design**. Desktop HTML and CSS edits update the preview immediately. Tablet users can inspect both sources.
2. Give elements unique HTML ids. Open **Purpose** to describe their behavior. Focusing a purpose on desktop highlights its element. Duplicate ids share a purpose. A missing element keeps its note until you clear it. Large lists have a filter and page controls.
3. Draw on the canvas with **Drawing on**. The pen layer stays aligned with the same 1200 × 800 surface on both clients. **Undo stroke** removes the last stroke. On a tablet, undo covers strokes added since the last shared revision.
4. Choose **Save design** to create a shared revision. On a tablet, choose **Publish** and confirm. Desktop **Reload** asks before discarding local changes and keeps the original draft if the read fails. Tablet **Discard local edits** returns to the last confirmed base even while offline.
5. On desktop choose a chat from the project and **Add to chat**. Saturn saves any unsaved design first and inserts an editable request referencing that revision. Review the request before sending. On tablet, publish before choosing an agent.

The preview draws a supported subset of static HTML and CSS as Anomaly Rune UI elements. It skips scripts, navigation and external resources. An unsupported style may look different from its rendering in a browser. The original source remains editable. The pen layer accepts 500 strokes and 30,000 points in total. The document allows up to 500 purposes, ids up to 128 UTF-8 bytes and notes up to 4096 bytes each. The server checks a 1,000,000-byte limit on the complete serialized design.

## Concurrent edits

The desktop view checks for a newer revision every 2.5 seconds while open. A connected, foreground tablet checks every three seconds on the current design. The request includes the last published version, so unchanged designs need no document transfer. The clients defer updates during gestures, source composition or unfinished tablet notes. Replies belong to the machine, project and active request that produced them.

The clients merge independent HTML, CSS and per-id purpose changes. Concurrent pen additions follow the published strokes in their original order. If both clients changed the same field differently, the view shows the local and published values. **Keep mine** and **Use published** settle one difference at a time. Conflicting sketches have side-by-side previews on desktop and stacked previews on tablet. If combining two valid drafts would exceed the limits, choose which sketch or complete design to keep. A choice only updates the local draft. Saving still requires the latest version and explicit user action.

## Reviews and history

Open **Proposals** or **History** from a clean draft. An agent can read and propose a design. The daemon prevents proposals from replacing pen strokes. The clients compare a proposal against its recorded base and preserve later, independent edits. Overlapping changes and missing base revisions block acceptance. Return to the live design to inspect the new revision or ask for an updated proposal.

Accepting a proposal or selecting an earlier revision on desktop opens an editable draft. **Save design** publishes the result as a new revision. Discarding that draft leaves a pending proposal available. The tablet has a separate confirmation step for publishing or dismissing a proposal.

## Checks

From the repository root, build the daemon and use the native desktop development environment.

```sh
cargo build --locked -p saturn-daemon --bin saturnd
cargo test --locked --manifest-path clients/design/Cargo.toml
cd prototypes/rune
cargo test --locked --bin saturn-rune-demo design::
cargo build --locked --bin saturn-rune-demo
python3 -B bench/design.py --no-snapshots
```

The [native desktop fixture](../prototypes/rune/bench/design.py) uses a private Xvfb display, temporary project, authenticated loopback daemon, local CLI fixture and a competing editor. It checks all 500 purpose entries, filtering, drawing near the point and stroke limits, conflict resolution, explicit publication, proposal rebasing, history and the unsent chat handoff.

The [tablet fixture](../clients/mobile/src/tests/daemon/design.rs) is part of the [mobile daemon test](rune-mobile.md#isolated-mobile-and-daemon-test). It runs two connections to the same temporary project and drives Rune's tablet widget tree on the host. Pen accuracy, native text input and background transitions still require the signed device checks.
