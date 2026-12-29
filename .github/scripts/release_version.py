"""Reserve one stable Windows release per merged PR, including workflow reruns."""
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def update_version(path, old, new):
    # Preserve everything outside AlderFlow's own version, including lockfile pins.
    file = Path(path)
    text = file.read_bytes().decode()
    header = "[package]" if path == "Cargo.toml" else "[[package]]"
    entry = re.compile(
        rf'(?m)(^{re.escape(header)}\r?\nname = "alderflow"\r?\nversion = ")'
        rf'{re.escape(old)}("\r?$)'
    )
    result, count = entry.subn(lambda m: m[1] + new + m[2], text)
    if count != 1:
        raise SystemExit(f"Expected one AlderFlow {old} entry in {path}.")
    file.write_bytes(result.encode())


def version_at(revision):
    version = tomllib.loads(git("show", f"{revision}:Cargo.toml"))["package"]["version"]
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version):
        raise SystemExit("Cargo.toml must contain a stable X.Y.Z version.")
    return version


def reserve(pr, bump):
    number = int(pr["number"])
    merge = pr["merge_commit_sha"]
    if not re.fullmatch(r"[0-9a-f]{40}", merge):
        raise SystemExit("Missing merge commit.")
    marker = f"AlderFlow-Release-For: #{number} ({merge})"
    git("config", "user.name", "github-actions[bot]")
    git("config", "user.email", "41898282+github-actions[bot]@users.noreply.github.com")

    # Another merge can advance main even while release workflows are queued.
    for attempt in range(3):
        if attempt:
            git("fetch", "--tags", "origin", "main")
            git("switch", "--detach", "FETCH_HEAD")
        base = git("rev-parse", "HEAD")
        git("merge-base", "--is-ancestor", merge, base)
        previous = git("log", "--first-parent", "--fixed-strings", f"--grep={marker}",
                       "-1", "--format=%H", base)
        if previous:
            tag = "v" + version_at(previous)
            if git("rev-parse", f"refs/tags/{tag}^{{commit}}") != previous:
                raise SystemExit(f"The tag for PR #{number} is missing or has changed.")
            return tag, previous

        old = version_at(base)
        parts = list(map(int, old.split(".")))
        index = ("major", "minor", "patch").index(bump)
        parts[index] += 1
        parts[index + 1:] = [0] * (2 - index)
        new = ".".join(map(str, parts))
        tag = "v" + new
        if git("tag", "--list", tag):
            raise SystemExit(f"{tag} already exists. Refusing to replace another release.")
        for path in ("Cargo.toml", "Cargo.lock"):
            update_version(path, old, new)
        git("commit", "-m", f"Release AlderFlow {tag} from PR #{number}", "-m", marker,
            "--", "Cargo.toml", "Cargo.lock")
        revision = git("rev-parse", "HEAD")
        # Either both refs advance or neither does. Never force-push main or a tag.
        result = subprocess.run(["git", "push", "--atomic", "origin",
                                 f"{revision}:refs/heads/main", f"{revision}:refs/tags/{tag}"])
        if result.returncode == 0:
            return tag, revision
        remote = git("ls-remote", "origin", "refs/heads/main").split()[0]
        if remote == base:
            raise SystemExit("Could not publish the version commit and tag. Check branch rules.")
    raise SystemExit("main kept moving. Re-run this workflow to reserve the version.")


def main():
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    pr = event["pull_request"]
    if event["action"] != "closed" or not pr["merged"] or pr["base"]["ref"] != "main":
        raise SystemExit("Only pull requests merged into main can reserve a release.")
    labels = {label["name"].lower() for label in pr["labels"]} & {"major", "minor", "patch"}
    if len(labels) != 1:
        raise SystemExit("Use exactly one release label: patch, minor, or major. No version was changed.")
    tag, sha = reserve(pr, labels.pop())
    print(f"Release {tag} at {sha}")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"tag={tag}\nsha={sha}", file=output)


if __name__ == "__main__":
    main()
