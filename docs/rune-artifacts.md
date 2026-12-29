# Review a design with Artifacts

[Open the standalone page](../prototypes/artifacts/index.html) in a browser to try a refund dialog with synthetic data. Pick **B**, switch to **Phone**, press **Compare**, then add a note to the refund amount. **Edit a new version** creates B2, leaving B and its comments intact. The example has three states you can switch between. It runs offline.

## Use a Saturn project

1. Press `Space d` outside a text field in a live window. Open a [project design](rune-design.md). Choose a proposal or a historical revision to compare it with the current published version. **Whole page** cycles through the available element IDs. **Copy reference** copies a short description. **Draft feedback** appends to the proposal author's conversation when that chat is still accessible in the same project on the same machine. Check the draft before sending it.
2. Choose **Export Artifacts** and a new `.html` file. The published version is A. When present, your local draft, the proposal preview or the historical revision is B. Open the file in a browser or host it as a static page behind your own access controls. Every viewer receives every source, version, purpose, drawing and saved note. Inspect the content before sharing.
3. Pick a width. Select **1:1** to see unscaled text and scroll the preview, or **Fit** to see the whole design. **Compare** shows both variants and stacks them on narrow screens. Use **With** to change the comparison when there are more than two variants.
4. Choose **+ Note** or press `n`. Click or tap a spot, or move the marker with the arrows and press Enter. Hold Shift to move by one pixel. Add a comment. A note records the variant, viewport size, position and any example state. It stays there even if another version rearranges its elements. It does not follow a DOM node or a scroll position.
5. Press `e` to make a new version. Edit the HTML and CSS alongside a live preview and save the version in this tab. The desktop pen layer uses the original 1200 × 800 coordinates. The file preserves purposes and strokes when you edit a source.
6. Press `h` to prepare a feedback draft with the selected version's notes. Copy and review the draft in the desired conversation. No chat or upload runs in the portable file. To keep the whole review, choose **Save review** for a JSON file you can reopen with **Open review**, or **Download as HTML** for a fresh standalone copy. Check that the download succeeded before closing the tab.
7. For designs exported from Saturn, **Export variant** saves the selected design as a separate JSON file. In Saturn return to the same clean published design and choose **Import variant**. Import checks the base version, source, project and machine. A newer published design requires a fresh export. Review the local draft and use **Save design** when ready. The review notes stay in the review file. Import leaves outstanding proposals pending.

| Keyboard | Browser action |
| --- | --- |
| `[` or `]` | Switch versions |
| `1`, `2`, `3` | Desktop 1200 × 800, tablet 768 × 960, phone 390 × 844 |
| `c` | Toggle comparison |
| `n` | Place a note |
| `e` | Edit a new version |
| `h` | Draft feedback |
| Esc | Cancel placement or close a dialog |

Use `design.proposals`, `design.history`, `design.compare`, `design.latest`, `design.feedback`, `design.export` and `design.import` from the desktop command palette. `design.publish` focuses the confirmation button. [Personal mappings](rune-keyboard.md#personal-mappings) can bind these actions.

## Storage and rendering

The browser stores the working copy in the current tab. Serving the HTML through an authenticated static host gives each reviewer their own copy. There is no live synchronization between tabs. Exchange review JSON with collaborators using a trusted copy of the page. Treat downloaded HTML like an application and only open it from a trusted source. The origin stamp catches accidental imports against the wrong base. It provides no proof of authorship.

The portable renderer builds a restricted static HTML tree inside a scriptless sandboxed frame with its own resource policy. CSS uses the browser's layout engine. Embedded apps, external assets, scripts and navigation are excluded from the preview. Text inputs are disabled. Original sources remain in the file. The native canvas draws a smaller HTML and CSS subset. Compare browser behavior with the implemented app before shipping. The sample never touches a real payment system.

The review format `saturn.artifacts.v1` supports 60 versions, 500 notes and up to 12 MB of JSON. Each design still has the [published model limits](rune-design.md#working-on-a-design). Native import accepts one `saturn.variant.v1` document. Keep source files with the exported design if you need to reapply a variant after the project changes.

## Checks

From the repository root, use a Chromium executable that can run with its sandbox enabled and a Node environment with Playwright installed.

```sh
export SATURN_E2E_EXECUTABLE="$(command -v chromium)"
node --test prototypes/artifacts/test.mjs
cargo test --locked --manifest-path prototypes/rune/Cargo.toml --bin saturn-rune-demo design::
cargo test --locked --manifest-path prototypes/rune/Cargo.toml --bin saturn-rune-demo \
  design::tests::browser_variant_roundtrip -- --ignored --exact
python3 -B prototypes/rune/bench/design.py --no-snapshots
```

The browser tests include phone widths, keyboard editing, note placement, downloaded files, malicious markup and network isolation. The round trip test exports a real native proposal, edits it in Chromium and reopens the browser download in the native client. The [desktop checks](rune-design.md#checks) exercise the native review flow with a disposable project.
