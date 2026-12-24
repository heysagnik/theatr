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

## Not measured yet
- Whole tasks in real apps, repeated ten times
- Other people's voices, accents and microphones
- Other graphics cards
