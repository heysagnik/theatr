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

### Changed
- Setup is one screen with one button.
- Listening starts and stops only with the shortcut, and the microphone is closed in between.
- "Play" uses what is on screen, the open player or YouTube; Spotify only when asked for.
- One local model, LFM3-VL-2B, replaces two.

### Fixed
- No terminal window opens beside setup.
- Theatr opened by its installer can use linked folders.
- Sites and searches stay in the private window while you browse privately.
- Opening apps that have no Start menu shortcut, such as those from the Store, and app names
  that were misheard as a similar word.
- Private windows, spoken web addresses and "please …" requests.
- Pressing a control that only resembles the one asked for.

### Removed
- The wake word, online research, history, and rewriting of spoken commands.
