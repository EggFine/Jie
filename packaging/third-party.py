#!/usr/bin/env python3
"""Writes THIRD-PARTY.txt: the crates built into Jie and the license texts they ask to be passed on."""
import json, pathlib, re, subprocess

MIT = """Copyright (c) the authors named above

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES
OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""

root = pathlib.Path(__file__).resolve().parent.parent
targets = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin"]
used = set()
for t in targets:
    out = subprocess.run(["cargo", "tree", "--locked", "-p", "jie", "-e", "normal", "--target", t, "--prefix", "none", "--format", "{p}"],
                         cwd=root, capture_output=True, text=True, check=True).stdout
    used |= {tuple(l.replace("(*)", "").replace("(proc-macro)", "").split()[:2]) for l in out.splitlines() if "(/" not in l and l.strip()}
meta = json.loads(subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1"], cwd=root, capture_output=True, text=True, check=True).stdout)
texts, names, bare = {}, [], []
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if (p["name"], "v" + p["version"]) not in used:
        continue
    names.append(f"{p['name']} {p['version']}  ({p['license']})")
    here = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(here.iterdir()) if f.is_file() and re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", f.name)]
    # Where there is a choice, the MIT text is the one used.
    mit = [f for f in files if "mit" in f.name.lower()]
    if mit:
        files = [f for f in files if "apache" not in f.name.lower()]
    for f in files:
        t = f.read_text(errors="replace").strip()
        texts.setdefault(re.sub(r"\s+", " ", t), [t, []])[1].append(p["name"])
    if not files:
        by = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or "its authors"
        bare.append(f"{p['name']} {p['version']}: {p['license']}, by {by}, {p['repository']}")
line = "\n\n" + "-" * 80 + "\n\n"
parts = ["Jie is built from its own code and the crates below. Jie for one system holds only\nthe crates which that system needs.\n\n" + "\n".join(names)]
parts.append("This software is based in part on the work of the Independent JPEG Group.\n\nIt also holds parts of the Rust standard library, Copyright (c) The Rust Project\nContributors, under the MIT license.")
if bare:
    parts.append("These crates come without a license file of their own and are used under the MIT license\n"
                 "where they offer it, whose text follows:\n\n" + "\n".join(bare) + "\n\n" + MIT)
parts += [", ".join(dict.fromkeys(who)) + ":\n\n" + t for t, who in texts.values()]
(root / "THIRD-PARTY.txt").write_text(line.join(parts) + "\n")
print(len(names), "crates,", len(texts), "texts,", len(bare), "without a file")
