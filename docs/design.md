# Design notes

Why Theatr works the way it does. For the overall flow, see [architecture.md](architecture.md).
For how changes are measured, see [evaluation.md](evaluation.md).

## One Rust binary plus llama.cpp

| Part | Choice | Why |
|---|---|---|
| App and agent loop | Rust, single binary | No interpreter to load or ship; real threads |
| Models | `llama-server` child processes on localhost | Runs speech (Cohere) and one model for everything else (LFM3-VL 2B); has CUDA, Metal, Vulkan and CPU builds |
| Overlay | Own renderer (`winit` window, `tiny-skia` drawing) | Small and identical on all three systems |
| Audio | `cpal` + Silero voice detection (ONNX) | Small, and runs on the processor |
| Screen controls | Windows UI Automation | Names, roles and structure, straight from the app |
| Input and capture | `enigo`, `xcap` | Cross-platform |

**Why not a web shell (Tauri or Electron).** A web view cannot blur the desktop behind its own window, and it adds a browser
engine to an app that draws one small pill. The system blur effects do not follow
a 24 px capsule outline on Windows either, so the glass stays our own: capture
what is behind, blur it, clip it to the pill.

**Why keep llama.cpp as a separate process.** A model crash does not take the app
down, and the GPU build can differ per machine without rebuilding the app.

## What was meant, before what is on screen

The command model can only pick from on-screen controls, so "minimize the browser" became a
click on Back. Requests now go through three layers, and the first that knows the answer acts:

1. `intent.rs`: words to steps, in code, well under 1 ms. Volume, media, apps, sites, windows,
   shortcuts, dictation, web and site search, and several steps in one sentence. Chatter gives none.
2. `planner.rs`: a button named exactly as it is labelled, or by a common synonym.
3. LFM3-VL on the control list, then on a picture. `sensible()` refuses choices that
   contradict the words.

`desktop.rs` carries out the steps with Windows itself: the default browser, open windows and
tabs, the master volume, and the system's media sessions. Spotify is always the website.

- Listening, reading the screen and planning overlap; the steps of one sentence run in order,
  each checked before the next. "Stop" or a newer request ends them.
- The pause that ends a sentence depends on the words: 200 ms for a complete command such as
  "volume up", 900 ms when it breaks off ("open Spotify and ...").
- "A bit more", "again" and "too much" refer to the last thing done, for 20 seconds. Closing and
  deleting are never repeated that way. "Clear it" means the text box used last.

## Private windows and app names (`desktop.rs`)

- If the browser window used last is private, sites and searches open there, and only private
  tabs are looked through. Otherwise private tabs are left alone. Browsers are recognised by
  their own mark in the title; Chrome drops it after the first page, so a Chrome window is only
  known if Theatr opened it or saw it new.
- Apps come from the Start menu shortcuts and the Apps folder, which also lists Store apps. An
  app with exactly the name asked for comes before a window that only mentions it. If nothing
  has the name, on screen either, the one app that sounds like it is opened ("cloud", Claude).

## Assistant tasks (`assistant.rs`)

Read by plain rules before anything else, so they cost no model call and talk does not
start them ("I need to write to him" is not a request).

- **Compose and rewrite.** "Write an email to Sam about Friday" types into the box that
  has the keyboard, as the model produces it. Lines end with Shift+Enter; Enter is never
  pressed. No text box, or a terminal: a message and nothing typed. "Make this shorter"
  replaces the selected text; "summarize this" shows a summary. "Stop", or the box losing
  the keyboard, ends it.
- **Timers, reminders, notes.** Kept in `reminders.json` with the settings, so one that
  falls due while Theatr is closed rings at the next start. Notes, answers and reports go
  to Documents\Theatr. Time, date and simple sums are worked out in code.
- **Questions** ("explain …", "tell me a …") are answered by the model and marked "I think".
- **What leaves this computer:** nothing about you. Setup downloads the models, and "Check
  for updates" asks GitHub for the latest release (see Setup and updates).
  "Search for x" and "research x" open a web search in your browser, which sends it as any
  search would.

Not tried against real apps: typing a composed text, the selection commands, the timer
notification. No email or calendar.

## Task loop (`harness.rs`, `agent/task.rs`)

Simple commands keep their fast path. A request goes to the loop only when it starts
with an order, names a change or a second step (`is_task`), and the grammar could only
guess at it. Loop: look, choose one tool, act, check, then go on, ask or give up.

- **Tools**: click, type, press Enter or Escape, scroll, open, done, give up. The reply is
  held to a schema of exactly the numbers and words allowed at that moment.
- **Tied to the goal**: type only text the person said; open only apps they named; click only
  what shares a word with the goal or is a usual way there (menu, settings, view...);
  delete, send or pay only when asked, still held first, and after the named item is picked.
  Refused controls are not even shown to the model, so screen text cannot steer it.
- **Checked**: a switch is read before and after, and only that is reported "Done". Other
  steps must change the screen, and the end says "Please check the result". A step that
  changes nothing is not tried again.
- **Ambiguity**: two controls the goal names equally well give one question; the next
  words ("the second one", a name) answer it.
- **Limits**: 8 actions, 60 s, 2 refusals, 2 steps without effect. "Stop" ends it between
  any two calls.
- **Trace**: one line per task in `logs/traces.jsonl` (goal, each tool, ms, result, end).
- **Another model** can implement `harness::Model`; only the local one is wired in.

Scored on a pretended computer (`harness/sim.rs`), LFM3-VL choosing: 13 of 13 tasks it was
tuned on, 8 of 8 held out, model call p50 about 0.2 s. Read this as the loop working, not
the model being clever: screens there have few controls, code opens apps and works
switches, and the rules leave little to choose from. Not yet run on a real app. Known
limits: real screens have far more controls; the "usual ways there" list will block some
paths; "the screen changed" is weak proof on a page that changes by itself.

## Memory (`personal.rs`)

- **Short term**, in the running program only: the last steps ("again", "a bit more"), what
  "it" was in a task, a question waiting for its answer.
- **Long term**: `%APPDATA%\theatr\memory.md`, plain text the person can edit. Preferences
  (browser, music app, name to sign with), other names for folders, and facts.
  "Remember that …", "forget my …", "what do you know about me".
- **Written** only from the person's own words, read by the fixed grammar, or from habit:
  a browser or Spotify asked for by name 5 times (80% of the time or more), unless
  `keep_history` was turned off, and announced the first time it is used. Nothing from the screen,
  web or a document. Passwords, PINs, card, account and ID numbers and keys are refused.
- **Used** to fill in which browser, music app, folder or signature is meant. It never
  authorises a step or shortens a hold, and only known browsers and music apps and existing
  folders are accepted, so an edited line cannot start a program.
- **Retrieved** sparingly: the name and at most 3 facts sharing a word with the request go
  into the writing and question prompts.
- **Settings**: one row, on or off, open the file, clear.

## Starting and stopping (`pill.rs`)

There is no wake word. The shortcut (Alt+Space) shows the pill and opens the microphone;
pressed again it hides the pill, closes the microphone and stops what is running. The tray
click and menu do the same. Every sentence heard while listening is a command; a leading
"Theatr," said from habit is read past. Hidden, the microphone is closed, not ignored. A
pill that only appears to say something (a reminder) does not listen.

## Typing or doing

- Commands are not rewritten; only dictation is tidied.
- "type x" types x as said, with no model (about 360 ms sooner for 8 words or more).
- "backspace", "backspace twice", "backspace three words": whole words, Ctrl+Backspace,
  never in a terminal. "type backspace" types the word.

## Timers in Windows Clock (`clock.rs`)

"Set a timer for ..." makes a timer in the Clock app by UI Automation, named "Theatr ...",
starts it, and says it is done only after seeing it count down. Clock is then minimised
(not closed) and focus goes back. If Clock is missing or anything cannot be confirmed, our
half-made timer is removed and Theatr's own timer is used, and the answer says so.
"Cancel the timer" stops and deletes only the timers listed in `clock-timers.txt`; other
timers and alarms are never pressed, apart from Clock's edit and done buttons. Reminders at
a clock time still use Theatr's own list. Live: 10 of 10 made, counted and cancelled.

## Stale work, and what is stored

- Model requests made while you speak are streamed and dropped when newer words arrive.
  Measured on this GPU with a request already running: command 628 to 468 ms, meaning 240 to
  152 ms, looking at a picture 816 to 587 ms. Nothing changes when the words do not change.
  A window change still only stops the action at the end.
- A control behind a risky-action wait is looked up again just before the click.
- Transcribing while you speak was not built: the speech model is not streaming, so the whole
  sentence still needs a pass after you stop, and earlier passes would only delay it.
- There is no history. `logs/theatr.jsonl` and `traces.jsonl` keep seven days. Someone who
  had "Keep history" off (`keep_history: false`) still has no words or screen text logged, no
  traces and no learned habits. An old `history.jsonl` is left where it is, unread.

## Everyday requests

Incognito, new tab or window, folders, copy, paste, undo, save, window sizing and taking back
typed text are decided by the grammar, never by a model (`intent/everyday.rs` holds the
regression phrases). A step the model proposes is kept only if the words bear it out, and a
screenshot answer is one point, checked against the tree where it has something there. "Delete what you have written" takes
back only the last text Theatr typed, and only if the box still ends with it. A finished
command is no longer dropped because something else was heard while it was being worked out.
Enter in a terminal is held like a risky action.

## Dictation

"Start typing" ... "stop typing", or "type ..." once (typed as said). Spoken marks and new line
or paragraph; spacing and capitals follow what was typed before. Hesitations and stumbles are
dropped and noise alone is ignored; no model rewrites the words (the polish call was removed).
"Delete that", "scratch that", "undo", "delete last word / sentence" touch only text Theatr
typed, and only if the box still ends with it. A command counts only as the whole utterance.
Dictation ends if another window comes forward, a key or mouse button is pressed (a flag
only; nothing is recorded), or the box loses the keyboard. The pill says it is on. Enter in a
chat app or terminal and Delete in File Explorer are held like other risky actions.
Held-out phrasing (20 cases, written first): 0 wrong. Not tried with a real voice.

## Setup and updates (`ui_app/setup.rs`, `update.rs`)

Setup is one screen: what it is, one button with the download size, links for the folder
and licences. Then one bar with Pause and Resume, then the shortcut, a live microphone
level and Start. Closing during a download resumes next time. Start with Windows (off) and
asking before risky actions (on) are only in Settings.

Updates happen only when "Check for updates" in Settings is pressed. It asks
`github.com/<REPO>/releases/latest` over HTTPS with nothing added: no identifiers, no
settings. `REPO` in `update.rs` is empty until a repository is chosen, and then nothing is
asked. Redirects are followed only to github.com and its release download hosts. A release
is tagged `v1.2.3` and holds `theatr.exe` and `theatr.exe.sha256`; only a higher version is
offered, and a file that does not match its checksum is refused. The old exe is renamed to
`theatr.old.exe`, and put back if the new one does not show itself within 90 s. The
checksum comes from the same release, so it catches damage, not a taken-over repository;
signing would be needed for that.
