"""Draws requests nobody here has seen, for the finder's test. Different every run.

    python tests/draw_cases.py cases.json [seed]
    CASES=cases.json THEATR_LIVE=1 cargo test finder_cases -- --ignored --nocapture

"people": what a person told another to do on a real website, and what was then clicked
(McGill-NLP/WebLINX). "crowded": 100 real controls from many screens, one of them wanted
for what it is for (agentsea/wave-ui). Nothing is kept in the repository.
"""
import json
import random
import re
import sys
import time
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor

API = "https://datasets-server.huggingface.co/"


def get(path, **query):
    url = API + path + "?" + urllib.parse.urlencode(query)
    for wait in (0, 5, 15):
        time.sleep(wait)
        try:
            with urllib.request.urlopen(url, timeout=30) as reply:
                return json.load(reply)
        except OSError:
            pass
    return {}


def draw(rng, dataset, config, split, pages):
    first = get("rows", dataset=dataset, config=config, split=split, offset=0, length=1)
    total = first.get("num_rows_total", 0)
    starts = [rng.randrange(max(1, total - 100)) for _ in range(pages)]
    ask = lambda at: get("rows", dataset=dataset, config=config, split=split, offset=at, length=100).get("rows", [])
    with ThreadPoolExecutor(2) as pool:
        return [row["row"] for page in pool.map(ask, starts) for row in page]


def label(candidate):
    """What a screen reader would call it, or nothing."""
    part = lambda name: (re.search(r"\[\[" + name + r"\]\](.*?)(?=\[\[|$)", candidate, re.S) or ["", ""])[1].strip()
    named = dict(re.findall(r"([\w-]+)='([^']*)'", part("attributes")))
    text = part("text") or named.get("aria-label") or named.get("title") or named.get("placeholder") or named.get("value")
    tag = part("tag")
    kind = {"a": "link", "input": "textbox", "textarea": "textbox", "select": "combobox"}.get(tag, "button")
    if named.get("type") in ("submit", "button"):
        kind = "button"
    text = " ".join((text or "").split())
    return f"{kind} {text}" if 1 < len(text) <= 80 and "..." not in text else None


def people(rng, count):
    out = []
    for row in draw(rng, "McGill-NLP/WebLINX", "chat", "validation", 14):
        clicked = re.match(r'click\(uid="([^"]+)"', row["action"])
        # Only a click straight after someone asked: the words are about this click.
        said = re.search(r'say\(speaker="instructor", utterance="([^"]+)"\)\s*$', (row["action_history"] or "").strip())
        if not clicked or not said or not 2 <= len(said[1].split()) <= 16 or "..." in said[1]:
            continue
        shown = re.split(r"\(uid = ", row["candidates"] or "")[1:]
        named = {c.split(")")[0]: label(c) for c in shown}
        want = named.get(clicked[1])
        lines = list(dict.fromkeys(l for l in named.values() if l))
        if want and len(lines) >= 4:
            out.append([lines, said[1], want.split(" ", 1)[1] + "|"])
    rng.shuffle(out)
    everything = sorted({l for lines, _, _ in out for l in lines})
    for case in out:
        # The clicked one comes first in the data. Others are mixed in from other sites.
        names = {l.split(" ", 1)[1].lower() for l in case[0]}
        others = [l for l in everything if l.split(" ", 1)[1].lower() not in names]
        case[0] += rng.sample(others, min(20, len(others)))
        rng.shuffle(case[0])
    return out[:count]


def crowded(rng, count):
    rows = [r for r in draw(rng, "agentsea/wave-ui", "default", "train", 6)
            if r["OCR"] and r["purpose"] and r["language"] == "English" and 2 < len(r["OCR"]) <= 50]
    kinds = {"link": "link", "button": "button", "tab": "tab", "checkbox": "checkbox"}
    seen, unique = set(), []
    for r in rows:
        name = " ".join(r["OCR"].split())
        if name.lower() not in seen:
            seen.add(name.lower())
            unique.append((kinds.get(r["type"], "button"), name, r["purpose"]))
    out = []
    for _ in range(count if len(unique) > 20 else 0):
        screen = rng.sample(unique, min(100, len(unique)))
        kind, name, purpose = rng.choice(screen)
        wish = re.sub(r"^to ", "", purpose.strip().rstrip("."))
        out.append([[f"{k} {n}" for k, n, _ in screen], f"I want to {wish}", name + "|"])
    return out


if __name__ == "__main__":
    seed = int(sys.argv[2]) if len(sys.argv) > 2 else time.time_ns() % 1_000_000
    rng = random.Random(seed)
    sets = [["people", people(rng, 40)], ["crowded", crowded(rng, 40)]]
    if not all(cases for _, cases in sets):
        sys.exit("nothing drawn: the dataset server is busy, try again in a few minutes")
    with open(sys.argv[1], "w", encoding="utf-8") as file:
        json.dump(sets, file)
    print(f"seed {seed}:", ", ".join(f"{len(cases)} {name}" for name, cases in sets))
