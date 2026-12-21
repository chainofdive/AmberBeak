"""Collect license texts from Cargo's native runtime dependency tree.

This runs after the build. Nothing is downloaded from repository links, no
crate code is executed here, and paths to the developer's checkout stay local.
"""
import collections
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
EXTRA = ROOT / "packaging" / "licenses"
FILES = re.compile(r"(?:LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)(?:[-_.].*)?", re.I)


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--locked"], cwd=ROOT, text=True)


def dependencies():
    host = next(row.split()[1] for row in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if row.startswith("host:"))
    tree = cargo("tree", "-p", "amberbeak", "-p", "amberbeak-cli", "--edges", "normal,no-proc-macro",
                 "--prefix", "none", "--format", "{p}", "--target", host)
    keys = set(re.findall(r"^(\S+) v(\S+)", tree, re.MULTILINE))
    metadata = json.loads(cargo("metadata", "--format-version", "1",
                                "--filter-platform", host))
    packages = {}
    for package in metadata["packages"]:
        key = package["name"], package["version"]
        if key in keys and package["id"] not in metadata["workspace_members"]:
            if key in packages or not package["source"].startswith("registry+"):
                raise RuntimeError(f"review dependency source for {key}")
            packages[key] = package
    if not packages or len(keys) != len(packages) + len(metadata["workspace_members"]):
        raise RuntimeError("review workspace and dependency selection")
    return packages


def files(base):
    for path in sorted(base.rglob("*")):
        if not (FILES.fullmatch(path.name) or path.parent.name == "LICENSES"):
            continue
        if path.is_file() and not path.is_symlink() and base in path.resolve().parents:
            text = path.read_text(encoding="utf-8-sig").strip()
            # Some crates ship a plain relative path in place of a symlink.
            if text and not text.startswith("../"):
                yield text


def main():
    packages = dependencies()
    sqlx = next(Path(p["manifest_path"]).parent for (name, _), p in packages.items()
                if name == "sqlx")
    apache = (sqlx / "LICENSE-APACHE").read_text().strip()
    mit = (ROOT / "LICENSE").read_text()
    mit = mit[mit.index("Permission is hereby granted"):].strip()
    notices = collections.defaultdict(list)
    index = []
    for (name, version), package in sorted(packages.items()):
        label = f"{name} {version}"
        license_id = package["license"]
        source = f"https://crates.io/api/v1/crates/{name}/{version}/download"
        index.append(f"{label}    {license_id}\n{source}")
        base = Path(package["manifest_path"]).resolve().parent
        texts = list(files(base))
        extra = EXTRA / f"{name}-{version}.txt"
        if extra.is_file():
            texts.append(extra.read_text().strip())
        if name.startswith("sqlx-"):
            texts.append((sqlx / "LICENSE-MIT").read_text().strip())
        if not any(len(t) >= 500 for t in texts):
            if license_id == "MIT" and name in ("block", "seahash"):
                authors = ", ".join(a.split("<")[0].strip() for a in package["authors"])
                texts.append(f"MIT License\n\nAuthors listed by {name}  {authors}\n\n{mit}")
            elif license_id and "Apache-2.0" in license_id and " AND " not in license_id:
                texts.append(apache)
            else:
                raise RuntimeError(f"review missing license text for {label}")
        for text in dict.fromkeys(texts):
            notices[text].append(label)
    print("AmberBeak desktop client\nThird-party notices\n")
    print("The list covers the resolved native Cargo runtime graph. Some packages")
    print("may be removed during linking. Source archives are linked below.")
    print("The included license texts may present multiple licensing options.\n")
    print("\n\n".join(index))
    for text, labels in notices.items():
        print("\n" + "=" * 72 + "\n" + ", ".join(labels) + "\n\n" + text)
    print(f"Collected notices for {len(index)} dependencies", file=sys.stderr)


if __name__ == "__main__":
    main()
