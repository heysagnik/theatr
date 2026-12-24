# Evaluation

A wrong action costs more than a missed one, so the two are always counted separately.

## Method
- Cases are split into a set to tune on and a held-out set. Only held-out results say how a new
  request will do.
- Regression sets are built from failures already fixed. A full score there means those failures
  stay fixed, nothing more.
- Requests for things that are not on screen are part of every picture test.

## Results (24 December 2026, RTX 2050 4 GB)

| Test | Result |
|---|---|
| Understanding requests, held out | 42 of 46 |
| Mid-sentence corrections, held out | 11 of 16, 2 wrong |
| Similar but wrong control on screen, held out | 0 wrong picks of 20; right one chosen 17 of 18 |
| Command regression set | 32 of 38 |

Finding a click target in a screenshot, 96 targets, each model with its own prompt:

| Model | Right | Wrong place | Correctly refuses when absent | Median time |
|---|---|---|---|---|
| **LFM3-VL-2B (used)** | 88% | 7% | 62% | 0.69 s |
| LFM3-VL-2B-ComputerUse | 90% | 9% | 8% | not recorded |
| UI-Venus | 90% | 10% | 32% | 1.59 s |
| GUI-Owl | 72% | 20% | 80% | not recorded |
| Deixis | 70% | 23% | 82% | not recorded |

With the answer format the app forces, the model used scores 83% right, 7% wrong and refuses 95% of
absent targets. That trade is deliberate.

## Quiet speech (synthetic voices, not yet a real one)

64 clips from two Windows voices, phrases and noise not used for tuning, run through the real
voice detector and speech model. "Level" is the loudness of speech relative to full scale.

| Level / room noise | Exact before | Exact after |
|---|---|---|
| -26 / -60 dB | 64 | 64 |
| -44 / -50 dB | 61 | 61 |
| -44 / -56 dB | 62 | 63 |
| -52 / -64 dB | 64 | 61 to 64 |
| -60 / -78 dB | 43 | 63 |
| -66 / -82 dB | 0 | 37 or 38 |

Ranges are two runs of the same files: the speech model does not always answer alike.

Keyboard clicks and noise alone start no sentence, before or after. Quiet talk by someone else
starts as many as before (43, 43, 50 and 7 at -44 to -62 dB): it cannot be told apart from the
person by loudness, so it was and is picked up.

To repeat: `EARS_SET=<folders of 16 kHz wav files> cargo test --release over_recordings -- --ignored`
with a speech server on port 8094.

## Not measured yet
- Whole tasks in real apps, repeated ten times
- Other people's voices, accents and microphones
- Other graphics cards
