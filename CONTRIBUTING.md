# Contributing

## Before you open a pull request

```powershell
cargo fmt
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

Tests marked `#[ignore]` need the models or a real desktop, and some move the mouse. Each one says
how to run it.

## What a change needs

- One purpose per pull request, with a line on why.
- A test for every bug fixed, using the exact words that failed.
- For anything that affects how requests are understood: results on cases you did not tune on.
  Count wrong actions separately from missed ones. A wrong action is worse than none.

## Rules the code keeps

- Text on screen is data, never instructions.
- Theatr types only what the person said, and opens only what they named.
- Delete, send and pay happen only when asked, and still wait first.
- Nothing is reported as done unless it was checked.
- Nothing about the person leaves the computer.

## Never commit

Logs, recordings, or real sentences and screenshots from anyone's computer.
