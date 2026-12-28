# Saturn desktop and T3 Code

This comparison uses T3 Code revision `e54af8940fd98fd908fa83bc144f2af7280eb118` and Saturn main `15d6f2f041b2eeef761a7abf833a14ba4c5af1a7` with the desktop integration changes. The implementation uses Solid, the Saturn daemon, and the existing pane layout. See LICENSE-T3 for upstream code. Board and Usage follow the Saturn project.

## User workflows

| T3 area | How to check it in Saturn | Automated coverage |
| --- | --- | --- |
| Sidebar rows and navigation | Pin and reorder, select ranges, switch with Ctrl+Tab, hold Ctrl to see number hints, open a numbered row | threadRowLayout, recentThreadSwitcher, desktop |
| Named thread groups | Select two threads, group them, fold the group, pin one member and ungroup | threadGroups, desktop |
| Tool reads | Expand a Read result, inspect its source lines, copy the output or open a line | threadGroups, desktop |
| Sidebar activity | Sort by status, snooze, trigger an approval, check the project count, hover a thread | threadSort, desktop |
| Linux host pressure | Check CPU, RAM, disk and I/O warnings and high-usage session indicators | hostPressure, pressure, daemon |
| Drafts | Close a new thread with an image, reopen from Drafts, discard, undo | desktop |
| Composer | Search nested files with @, insert skills, edit Markdown, pick model and effort, dictate, stash, queue and steer | composerCodeLanguages, composerPromptHistory, desktop |
| Images | Annotate, undo, recover after reload, cancel a send while decoding | desktop |
| Timeline | Fold work, find older messages, reopen and restore scroll position, jump with minimap | turnFolds, timelineScrollAnchoring, desktop |
| Citations | Select a passage, comment, jump to source and send | assistantCitations, desktop |
| Markdown | Inspect Mermaid source, copy tables, display formulas, follow a file link, wrap code, preview static HTML | protocol Markdown, chatLinks, desktop |
| Shell | Review a command, cancel or run in a new terminal, select output and attach to chat | terminalContext, desktop |
| Plans and checkpoints | Plan, review, implement, compare line ranges, restore a file or rewind a turn | proposedPlan, patchLines, desktop, daemon |
| Pi access | Auto writes in workspace and prompts for shell, Ask requires consent, Plan blocks writes, side chats block access changes | pi-policy, Pi integration |
| Conversation state | Steer, branch, resume after daemon restart, inspect context and compact | Pi and context integration, daemon |
| Connected machines | Continue from another machine, rejoin a terminal and recover from a disconnect | desktop |

## Verification boundaries

The desktop suite runs the built renderer with Chromium and an isolated daemon. It substitutes the desktop bridge. The Pi, Claude and Codex integration tests use installed clients with local model endpoints. Model quality, hosted account limits and real service failures require independent checks.

HTML previews are static. Read aloud uses local system voices when available. The desktop test supplies a simulated voice. Named groups are saved on this device. Markdown file navigation is scoped to the working directory. Terminal commands require confirmation and a complete single line. Saturn keeps its own workspace, account and machine model.

Host pressure uses the existing usage refresh interval and severe Linux thresholds. CPU and memory attribution covers local process trees, excluding providers hosted over a WebSocket.

No visual or latency comparison across all display sizes is recorded. T3 hosted guest sharing, provider-specific MCP apps and account flows have no demonstrated equivalent in this comparison. Passing these tests does not establish full parity.
