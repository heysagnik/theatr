# Architecture

Code looks at the window as a tree and settles what it can. The local model (LFM3-VL-2B)
is asked only for what code cannot settle. The pointer then does it as a person would.

## Flow

### From words to a plan

```mermaid
flowchart TD
    mic(["You speak (Alt+Space)"]) --> ears["<b>Ears</b><br/>sound to words"]
    ears --> asked["<b>Settle</b><br/>'red, no, blue' becomes blue"]
    asked --> grammar{"<b>Grammar</b><br/>exact command?"}
    grammar -->|"unsure"| choose["<b>Choose</b><br/>pick from what can be done now"]
    grammar -->|"yes, or several steps"| plan
    choose <-->|"nothing fits: look, try again"| learn["<b>Learn</b><br/>read the app's menus, once"]
    choose --> plan
    plan(["<b>Plan</b><br/>steps, one control, or a task"])

    classDef model fill:#6d4aff,stroke:#4c2fd6,color:#ffffff
    classDef code fill:#1f6feb,stroke:#1554b8,color:#ffffff
    classDef plan fill:#1a7f4b,stroke:#12603a,color:#ffffff
    class ears,choose model
    class asked,grammar,learn code
    class mic,plan plan
```

Purple asks a model, blue is code alone, green is where you or the result comes in.

### From a plan to a click

```mermaid
flowchart TD
    tree["<b>Tree</b><br/>read the window"] --> find{"<b>Find</b><br/>can code tell?"}
    find -->|"yes"| gate
    find -->|"no"| ask["<b>Choose</b><br/>pick from the likeliest ten"]
    ask --> gate{"<b>Gate</b><br/>allowed? risky?"}
    ask -->|"not in the tree"| look["<b>Vision</b><br/>text, then the picture"]
    look --> gate
    gate -->|"go"| drive["<b>Drive</b><br/>move, click, type"]
    gate -->|"not sure"| person(["Asks you, or waits"])
    drive --> check["<b>Check</b><br/>did it change?"]
    check --> finish(["Says what happened"])
    check -->|"task goes on"| tree

    classDef model fill:#6d4aff,stroke:#4c2fd6,color:#ffffff
    classDef code fill:#1f6feb,stroke:#1554b8,color:#ffffff
    classDef plan fill:#1a7f4b,stroke:#12603a,color:#ffffff
    class ask,look model
    class tree,find,gate,drive,check code
    class person,finish plan
```

| Stage | What it does | Where |
| --- | --- | --- |
| Ears | Silero VAD cuts the sound into utterances, Cohere Transcribe makes words, early guesses first | `ears.rs`, `models.rs` |
| Settle | a change of mind becomes the one request it comes to; tells requests from talk | `asked.rs` |
| Grammar | exact, common commands at once, with no model | `intent.rs`, `know.rs` |
| Choose | the model picks a number from what can be done now; a guess is not acted on | `choose.rs` |
| Learn | reads menus and site links, and remembers them | `shortcuts.rs` |
| Steps | Windows actions | `agent.rs`, `desktop.rs` |
| Read | sums up a page, answers from it, lists what is unread, from the window's own text | `digest.rs` |
| Task | several steps in one window | `harness.rs`, `agent/task.rs` |
| Tree, Find | ordinals, "in the sidebar", "next to X", likeness of names | `tree.rs`, `planner.rs` |
| Vision | what the tree does not have, in the opaque pane only if there is one | `vision.rs` |
| Drive | scrolls into view, moves the pointer, hit-tests, clicks, types | `drive.rs` |

A task loops over TREE, choose one tool, GATE, DRIVE, CHECK. It stays in the one window it
started in or opened.

## Threads
Each has one job and works on the newest item only, so nothing queues behind a slow model.

| Thread | Job |
| --- | --- |
| observe | reads the window as a tree when sound that may be speech starts, and learns from it |
| warm | gives the model the control list early, so the answer comes sooner |
| infer | words to plan: settle, grammar, choose, find |
| execute | carries out the plan; the only one that touches the screen |
| ring | timers |

Every request has a version. Newer words make a new one, and work for an old version is
dropped. Plans made from a guess are held until the sentence ends. Sound without words calls
nothing off. Pointer in the top left corner or Ctrl+Alt+Q stops everything.

## The model
Two `llama-server` processes on this computer: speech on the CPU, LFM3-VL-2B (4-bit) for
everything else. After five idle minutes both let go of their memory; opening the microphone
wakes them. Slots keep prompts cached apart: 0 reading pictures' text, 1 naming,
2 choosing, tasks, writing and pictures, 3 warming.

It chooses and does not write plans, because that is what a model this small does well:
1. **Name**: "connect my headphones" becomes a few names an app might use, or "talk".
2. **List**: controls on screen, the app's known features, what was learned, the app's command
   palette, apps that were named, common keys. Ranked by shared words; at most ten, plus "nothing".
3. **Pick**: a number, held to the list by a schema, with how sure it is. Two controls it cannot
   tell apart are asked about.

It is also told what was just done, for "send it" or "answer him". Closing, and anything risky,
is on the list only when asked for.

`choose::eval` scores this on made-up screens, part of them never used for tuning:
`MODEL_URL=http://127.0.0.1:8091 cargo test --release choose::eval -- --ignored --nocapture`

## Learning apps and sites
`shortcuts.rs` remembers how to use what it has seen, in `shortcuts.json` beside the logs, and
only in memory when history is off:
- **shortcuts** written on menus and buttons, or that the app reports;
- **which menu a command is in**, from a menu you have open, or by looking through the menus:
  once, when a request fits nothing on screen, or when you say "learn this app". Menus are
  opened and shut, and nothing in them is pressed;
- **a site's pages**, from the links in its own navigation, gone to through the address bar.

Not learned: anything in a private window; shortcuts shown by web pages; addresses with a query
or on another site; names that look like files; anything risky, closing or signing out. What is
read back from disk passes the same checks.

VS Code, Windows Terminal and Office also have a box that runs any command by name; one of the
listed choices uses it.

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
`flows.rs` notes where common things usually are: sign out, download, share, attach, check for
updates, add to cart, unsubscribe, block, report, export, change language or theme. For such a
request the model reads this as a "Usual way" line and chooses each step itself.

Two things are not left to it:
- an offer in the way ("Not now", "No thanks", "Reject all") is turned down, never accepted;
- a password box, or "save your work?", ends the task and says what is needed of you.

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

## Weak points (as of 2026-12-25)
- "The screen changed" is weak proof; a busy page can change by itself.
- The tree is read in one call that cannot be interrupted (3 s limit per call to the app).
- No planning: the task loop picks the next step only.
- Choosing is right about two times in three on made-up requests it was not tuned on.
- Only menus along the top of a window can be looked through; ribbons, right-click menus and
  submenus cannot. Nor can VS Code's, which do not say that they open: its command palette is
  used instead.
- Vision with a 2B model is wrong about one time in twelve on unfamiliar screens.

## Listening

No wake word. The shortcut shows the pill and opens the microphone; again, it hides the
pill, closes the microphone and stops what is running. Only dictation is tidied
(`dictation.rs`).

A change of mind is settled by code (`asked.rs`): what was taken back is gone before anything
is chosen, and after one nothing is deleted, sent or bought. Words that are not clearly a
request need a surer pick than a request does, or nothing is done. Finding a control on screen and choosing what to do are one step, `choose.rs`: name it, list
the ten likeliest, pick one. A label need not repeat what was said when the model is sure, but
it must share a word with it or with the model's own name for it. `tests/draw_cases.py` draws
requests of other people on real screens to test this, different ones every time.

Otherwise a chosen label must carry what sets it apart (action word,
number, words that differ from its neighbours: `planner::fits_request`).

## What leaves this computer

Nothing about you: speech, screen and models stay here. Theatr's own web requests are the
model downloads in setup, and the update check when you press "Check for updates" in
Settings (to github.com only, and not at all until a repository is set in `update.rs`).
Searches and sites open in your browser.

More detail: [design.md](design.md). Plans: [roadmap.md](roadmap.md).
