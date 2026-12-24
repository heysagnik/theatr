# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com), and versions follow
[Semantic Versioning](https://semver.org).

## [Unreleased]

### Added
- An installer for one person, with no administrator rights, and an uninstaller.
- Finding things by the structure of the window: lists, cards, dialogs and regions.
- Drive mode: the pointer visibly moves, clicks, scrolls and types.
- Reading the picture when a window has no usable accessibility tree.
- "Check for updates" in Settings.
- Knowing common apps: "open VS Code extensions", "show downloads in Edge", "new slide", and more
  pages of Windows Settings.
- Split screen: "split the screen", "open Notepad in split screen".
- Making files and folders, opening files to edit, and copying a file by its name.
- Screen brightness: "increase the brightness", "set the brightness to 70 percent".
- Workflows for common requests such as "sign out", "download this" or "check for updates",
  where the model is told the usual way; pop-up offers are turned down and sign-in pages left to you.
- "Open the first mail" and "open the mail from Sam" pick the row in the mail list.
- When something is not in sight, the task loop looks through menus for it instead of giving up.
- Unmuting reels and short videos, and "copy everything to Notepad".
- Say "wait" or "no" to stop, then "go on" or what you meant instead ("no, the second one").
- A switch that already shows what you asked for is left alone, as is a video already playing or paused.

### Changed
- Setup is one screen with one button.
- Listening starts and stops only with the shortcut, and the microphone is closed in between.
- "Play" uses what is on screen, the open player or YouTube; Spotify only when asked for.
- One local model, LFM3-VL-2B, replaces two.
- Theatr waits for the window to come to rest after a click instead of a fixed time.
- A task may press a plain button again on a new screen, and stops when it is going round in circles.

### Fixed
- "Close x" closes the tab of that name and never the whole browser window. "No" and
  "don't close" call off what is about to happen.
- "Pause the music" pauses the music and not a video that also plays.
- Drive mode can be seen: the blue pointer goes along with the mouse, at a speed the eye can follow.
- Files and folders open in File Explorer, with "open it" and "double click" as well as by name.
- "Pause" pauses the video in front rather than another tab's player.
- "Close the Spotify tab" closes that tab, and closing a tab is checked before it says so.
- No terminal window opens beside setup.
- Theatr opened by its installer can use linked folders.
- Sites and searches stay in the private window while you browse privately.
- Opening apps that have no Start menu shortcut, such as those from the Store, and app names
  that were misheard as a similar word.
- Private windows, spoken web addresses and "please …" requests.
- Pressing a control that only resembles the one asked for.
- The mouse in the top-left corner closed Theatr. It now only stops what is being done,
  and the log records how Theatr was closed.

### Removed
- The wake word, online research, history, and rewriting of spoken commands.
