"""Read PR prose or this push's messages as data, never as workflow commands."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

HEADINGS = {"zh-TW": "繁體中文", "ja": "日本語", "en": "English"}
ALIASES = {"zh-tw": "zh-TW", "zh-hant": "zh-TW", "繁體中文": "zh-TW",
           "ja": "ja", "ja-jp": "ja", "日本語": "ja", "en": "en", "english": "en"}
EMPTY = {"zh-TW": "本版未提供更新說明。", "ja": "このバージョンの更新内容はありません。",
         "en": "No release notes were provided for this version."}
WORK = Path(os.environ["RUNNER_TEMP"]) / "alderflow-notes.json"


def language(text):
    if re.search(r"[\u3040-\u30ff]", text):
        return "ja"
    if re.search(r"[\u3400-\u9fff]", text):
        return "zh-TW"
    return "en"


def sections(text, *, pr):
    """Extract an ATX Release Notes section up to its next sibling or parent.

    Explicit language headings are optional. Keep nested feature/fix headings
    and bullets. A commit without headings uses its subject and body.
    """
    text = re.sub(r"<!--.*?-->", "", text, flags=re.S)
    notes_level = None
    selected = None
    groups = {}
    fence = None
    for line in text.splitlines():
        boundary = re.match(r"^ {0,3}(\x60{3,}|~{3,})", line)
        if boundary:
            mark = boundary[1][0]
            fence = mark if not fence else None if fence == mark else fence
        match = None if fence else re.match(r"^ {0,3}(#{1,6})\s+(.+?)\s*$", line)
        if match:
            level = len(match[1])
            title = match[2].strip(" #*:：").casefold()
            code = ALIASES.get(title)
            if title == "release notes" and notes_level is None:
                notes_level = level
                selected = None
                continue
            if code and (notes_level is not None or not pr):
                selected = code
                continue
            if notes_level and level <= notes_level:
                break
        if pr and notes_level is None:
            continue
        if not pr and re.match(r"^(?:Co-authored-by|Signed-off-by|Reviewed-by):", line, re.I):
            continue
        groups.setdefault(selected, []).append(line)

    parts = {key: "\n".join(lines).strip() for key, lines in groups.items()}
    raw = parts.pop(None, "")
    if raw:
        source = language(raw)
        parts.setdefault(source, raw)
    return {key: value for key, value in parts.items() if value}


def collect():
    items = []
    if os.environ["GITHUB_REF"] == "refs/heads/develop":
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        commits = event.get("commits") or [event.get("head_commit") or {}]
        for commit in commits:
            item = sections(commit.get("message", ""), pr=False)
            if item:
                items.append(item)
    elif number := os.environ.get("PR_NUMBER"):
        pr = json.loads(subprocess.check_output(
            ["gh", "api", f"repos/{os.environ['GITHUB_REPOSITORY']}/pulls/{int(number)}"]
        ))
        item = sections(pr.get("body") or "", pr=True)
        if item:
            items.append(item)
    items = items or [EMPTY]
    WORK.write_text(json.dumps(items, ensure_ascii=False), encoding="utf-8")
    missing = any(set(item) != HEADINGS.keys() for item in items)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"translate={str(missing).lower()}", file=output)


def translator():
    # Inference runs on the GitHub runner with a pinned public model. No PR or
    # commit text is sent to a translation service. Prefer human translations.
    from opencc import OpenCC
    from transformers import M2M100ForConditionalGeneration, M2M100Tokenizer

    model_id = "facebook/m2m100_418M"
    revision = "55c2e61bbf05dfb8d7abccdc3fae6fc8512fd636"
    tokenizer = M2M100Tokenizer.from_pretrained(model_id, revision=revision)
    model = M2M100ForConditionalGeneration.from_pretrained(model_id, revision=revision).eval()
    tw = OpenCC("s2twp")
    simplified = OpenCC("t2s")
    codes = {"en": "en", "zh-TW": "zh", "ja": "ja"}

    def translate(text, source, target):
        def prose(value):
            if not value.strip() or not any(c.isalpha() for c in value):
                return value
            if source == "zh-TW":
                value = simplified.convert(value)
            tokenizer.src_lang = codes[source]
            encoded = tokenizer(value, return_tensors="pt")
            if encoded.input_ids.shape[1] > 384:
                # Split long lines rather than silently discarding the tail.
                mid = len(value) // 2
                cut = value.rfind(" ", mid // 2, mid) + 1 or mid
                return prose(value[:cut]) + " " + prose(value[cut:])
            result = model.generate(**encoded, forced_bos_token_id=tokenizer.get_lang_id(codes[target]),
                                    max_new_tokens=768, num_beams=3)
            translated = tokenizer.decode(result[0], skip_special_tokens=True).strip()
            return (tw.convert(translated) if target == "zh-TW" else translated) or value

        output = []
        fenced = False
        for line in text.splitlines():
            if line.lstrip().startswith(("\x60\x60\x60", "~~~")):
                fenced = not fenced
                output.append(line)
                continue
            if fenced or not line.strip():
                output.append(line)
                continue
            prefix = re.match(r"^\s*(?:(?:[-*+]|\d+[.)]|#{1,6}|>)\s+)?", line)[0]
            pieces = re.split(r"(\x60[^\x60]+\x60|https?://\S+)", line[len(prefix):])
            output.append(prefix + "".join(
                part if i % 2 else prose(part) for i, part in enumerate(pieces)
            ))
        return "\n".join(output)
    return translate


def render():
    items = json.loads(WORK.read_text(encoding="utf-8"))
    translate = None
    for item in items:
        source = "en" if "en" in item else next(iter(item))
        for code in HEADINGS:
            if code not in item:
                if translate is None:
                    translate = translator()
                item[code] = translate(item[source], source, code)
    blocks = []
    for code, heading in HEADINGS.items():
        entries = []
        for item in items:
            text = item[code]
            if len(items) > 1:
                text = "- " + text.replace("\n", "\n  ")
            entries.append(text)
        # Budget per language before combining, so a long first locale cannot
        # push subsequent translations past GitHub's release body limit.
        content = "\n\n".join(entries)
        if len(content) > 4000:
            content = content[:3999].rstrip() + "…"
        blocks.append(f"## {heading}\n\n{content}")
    Path("release-notes.md").write_text("\n\n".join(blocks) + "\n", encoding="utf-8")


if __name__ == "__main__":
    {"collect": collect, "render": render}[sys.argv[1]]()
