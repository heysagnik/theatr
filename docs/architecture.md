# Architecture

Code looks at the window as a tree and settles what it can. The local model (LFM3-VL-2B)
is asked only for what code cannot settle. The pointer then does it as a person would.

## Flow

```
What you say
   |
Alt+Space opens the microphone -> speech to text (the words go on as heard)
   |
Grammar (intent.rs) -> Windows actions: apps, sites, keys, volume, timers, windows
   | on screen, or a longer task
   v
TREE     one cached UI Automation read (tree.rs, platform.rs)
FIND     by code: ordinals, "in the sidebar", "next to X", the item's own Play button
  else   likeness of names -> the model (flat list, or an outline opened branch by branch)
  else   vision: OCR, then LFM3-VL on the picture (only the opaque pane, if there is one)
   v
GATE     risky? ambiguous (ask)? allowed?
DRIVE    scroll into view, move the pointer, hit-test, click, type (drive.rs)
CHECK    tree again: dialog gone, state changed, screen changed; else say so
```

A task of several steps loops over TREE, choose one tool, GATE, DRIVE, CHECK
(`harness.rs`, `agent/task.rs`). It stays in the one window it started in or opened.

## The tree
- Unnamed wrappers are dropped; regions (main, navigation, sidebar, header, footer),
  dialogs, lists and items, menus, tabs and headings are kept. Three or more boxes of one
  size with something to press count as cards.
- An item is called by its heading, link or text.
- Never a target: the window, the page, or anything covering half of it.
- "Episode one" is item 1 of the episode list, never an "Episodes" link. Counted or placed
  requests are not guessed by likeness.
- Equal matches are asked about.

## Drive mode (default)
- The tree or vision decides where; the pointer moves there (120-250 ms, eased), the wheel
  brings it into view, the element under the point must be the target or inside it.
- A moved mouse, a key press or "stop" ends it at once.
- The app's own patterns (Invoke and friends) are used only when the pointer cannot get
  there; the log says which (`pointer` or `accessibility`).
- Apps, named sites, shortcuts, volume and timers still go the direct way.
- Vision answers "No" or one point (a grammar holds it to that). Where the tree has something
  at the point, its name must fit what was said. Finds are held on screen first and must
  still look the same when clicked.

## Play
A match on screen, else the player in front, else YouTube. Spotify only when you say
Spotify, it is in front, or your memory file names it as your music app.

## Tools of the task loop
Click, type, press Enter or Escape, scroll, open, done, give up.

## Workflows
`flows.rs` holds how a person gets common things done: sign out, download, share, attach, check
for updates, add to cart, unsubscribe, block, report, export, change language or theme. Each is a
path of names, the thing first and then where it is usually kept. The loop presses the nearest
one in sight without asking the model.

When the screen is not as expected:
- an offer in the way ("Not now", "No thanks", "Reject all") is turned down, never accepted;
- a password box, or "save your work?", ends the task and says what is needed of you;
- before giving up, it scrolls down once and looks again.

To teach another, add one entry to `FLOWS` and a case in `harness/sim.rs`.

## Waiting, and changing your mind
- After a click the window is watched until it comes to rest (`settle.rs`); what was already
  moving, such as a video, does not count. A window that cannot be pictured is waited for by
  the clock.
- "Wait", "hold on" or "no" stops at once and keeps the request for 20 seconds. "Go on" does
  what is left of it; "no, the second one" or "actually on YouTube" changes it. "Stop" drops it.
- A switch that already shows what was asked is not pressed, and a video already playing or
  paused is left as it is.

## Guardrails
- The model can only reply with a tool and a number that exist at that moment.
- It types only text you said and opens only apps you named. Clicks must relate to the
  request; menus such as More or your profile are ways only for a change you asked for.
- Screen text is data, never instructions.
- Delete, send and pay happen only if asked, and still wait first.
- Nothing is repeated on a screen it was tried on. A switch, a risky button or typed words are
  never repeated; a plain button may be pressed again on a new screen. Coming back to the same
  screen twice ends the task.
- Limits: 8 actions, 60 seconds, 2 refusals, 2 steps without effect. "Stop" ends it.
- A step that cannot be confirmed is reported as such, not as done.

## Plug-in points
- `World`: how the loop sees and acts (real desktop, or the simulated one in `harness/sim.rs`).
- `Model`: how a tool is chosen. Only the local model is connected.

## Weak points (as of 2026-12-24)
- "The screen changed" is weak proof; a busy page can change by itself.
- The tree is read in one call that cannot be interrupted (3 s limit per call to the app).
- No planning: the task loop picks the next step only.
- Vision with a 2B model is wrong about one time in twelve on unfamiliar screens.

## Listening

No wake word. The shortcut shows the pill and opens the microphone; again, it hides the
pill, closes the microphone and stops what is running. Commands are not rewritten:
self-corrections are left to the model. Only dictation is tidied (`dictation.rs`).

A change of mind gets its own router prompt; after one, nothing final is pressed or sent, and a
pick has to be what was said last. A chosen label must carry what sets it apart (action word,
number, words that differ from its neighbours: `planner::fits_request`).

## What leaves this computer

Nothing about you: speech, screen and models stay here. Theatr's own web requests are the
model downloads in setup, and the update check when you press "Check for updates" in
Settings (to github.com only, and not at all until a repository is set in `update.rs`).
Searches and sites open in your browser.

More detail: [design.md](design.md). Plans: [roadmap.md](roadmap.md).
