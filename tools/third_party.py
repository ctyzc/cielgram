"""Writes THIRD_PARTY_LICENSES.txt: the notices for everything linked into the Windows exe.

Run after `cargo build --release`:  python tools/third_party.py
"""
import json
import os
import pathlib
import re
import subprocess
import sys

TARGET = "x86_64-pc-windows-msvc"
ROOT = pathlib.Path(__file__).resolve().parent.parent
NAMES = re.compile(r"^(licen[cs]e|copying|notice|unlicense|copyright)", re.I)


# The ntgcalls notices cover every platform and every codec. cielgram is linked without these
# (src/calls/nocodec.rs), so their entries are left out of our copy.
LEFT_OUT = ("OpenH264", "dav1d", "libaom")

OUR_SECTIONS = {
    "LGPL components": """Parts of FFmpeg (LGPL-2.1-or-later) are statically linked into cielgram.exe.
The source of ntgcalls (LGPL-3.0) is at https://github.com/pytgcalls/ntgcalls and its build scripts
are linked above; with cielgram's own source (GPL-3.0) the program can be rebuilt and relinked
against modified versions of these libraries.""",
    "Patent notice": """cielgram is built without the H.264, HEVC and AV1 encoders and decoders that ntgcalls
normally carries (FFmpeg's codec lists, OpenH264, dav1d and libaom are not linked in). Voice calls
use Opus; VP8 and VP9 remain because WebRTC needs a video codec. WebRTC's parsers for H.264 and
H.265 network packets are still present; they do not encode or decode video.""",
}


def calls_notices(text):
    """Keeps the entries for what a Windows build of cielgram really contains."""
    lines = text.replace("\r\n", "\n").split("\n")
    names, dropped = set(), set(LEFT_OUT)
    for line in lines:
        cells = [c.strip() for c in line.strip("|").split("|")]
        if line.startswith("| ") and len(cells) == 6 and cells[0] != "Component":
            names.add(cells[0])
            if not ("All" in cells[5] or "Windows" in cells[5]):
                dropped.add(cells[0])
    start = next(i for i, line in enumerate(lines) if line.startswith("## WebRTC and its bundled"))
    names.update(line[4:] for line in lines[start:] if line.startswith("### "))
    out, skipping, replaced, removed = [], False, set(), set()
    for line in lines:
        # Only known headings end a section: some licence texts have headings of their own.
        if line.startswith("## ") or (line.startswith("### ") and line[4:] in names):
            title = line.lstrip("# ")
            skipping = title in dropped
            if skipping:
                removed.add(title)
            if title in OUR_SECTIONS:
                out += [line, "", OUR_SECTIONS[title], ""]
                replaced.add(title)
                skipping = True
        if line.startswith("| ") and line.split("|")[1].strip() in dropped:
            continue
        if not skipping:
            out.append(line)
    # A new ntgcalls version may rename things: better to stop than to ship a wrong list.
    missing = (set(OUR_SECTIONS) - replaced) | (set(LEFT_OUT) - removed)
    if missing:
        sys.exit(f"ntgcalls notices changed, not found: {', '.join(sorted(missing))}")
    return "\n".join(out).strip()


def calls_folder():
    """Where the ntgcalls archive was unpacked: it holds the library's own notices."""
    given = os.environ.get("NTGCALLS_LIB_DIR")
    if given:
        return pathlib.Path(given).parent
    target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    found = sorted(target.glob("release/build/**/ntgcalls-lib/THIRD_PARTY_NOTICES.md"), key=os.path.getmtime)
    if not found:
        sys.exit("ntgcalls notices not found: set NTGCALLS_LIB_DIR or run `cargo build --release` first")
    return found[-1].parent


def cargo(*args):
    return subprocess.run(["cargo", *args], cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout


def main():
    meta = json.loads(cargo("metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET))
    tree = cargo("tree", "--locked", "--target", TARGET, "-e", "normal", "--prefix", "none", "-f", "{p}")
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    packages = sorted(
        (p for p in meta["packages"] if p["source"] and (p["name"], "v" + p["version"]) in used),
        key=lambda p: (p["name"], p["version"]),
    )

    texts = {}  # licence text -> the crates that carry it
    index = []
    for p in packages:
        label = f'{p["name"]} {p["version"]}'
        index.append(f'{label}: {p["license"] or "see its licence file"} {p["repository"] or ""}'.rstrip())
        for file in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()):
            if file.is_file() and NAMES.match(file.name):
                text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
                texts.setdefault(text, []).append(f"{label} ({file.name})")

    calls = calls_folder()
    notices = calls_notices((calls / "THIRD_PARTY_NOTICES.md").read_text(encoding="utf-8"))

    rule = "=" * 78
    out = [
        "cielgram is distributed under the GNU GPL version 3 (see LICENSE).",
        "Its source code: https://github.com/ctyzc/cielgram",
        "",
        "Calls use NTgCalls (LGPL-3.0, https://github.com/pytgcalls/ntgcalls), linked statically,",
        "with FFmpeg (LGPL-2.1-or-later) inside. Their licences and those of their parts are at",
        "the end of this file. Crates under MPL-2.0 are used unmodified; their source is at the",
        "addresses in the list below.",
        "",
        rule, "Rust crates in the program", rule, *index,
    ]
    for text, owners in texts.items():
        out += ["", rule, *owners, rule, text]
    out += ["", rule, "Inter font (SIL Open Font License 1.1)", rule,
            (ROOT / "assets" / "fonts" / "LICENSE.txt").read_text(encoding="utf-8").strip()]
    out += ["", rule, "NTgCalls: LICENSE", rule, (calls / "LICENSE").read_text(encoding="utf-8").strip()]
    out += ["", rule, "NTgCalls: third-party notices", rule, notices, ""]
    named = {o.split(" (")[0] for owners in texts.values() for o in owners}
    bare = [p for p in packages if f'{p["name"]} {p["version"]}' not in named]
    listing = [f'{p["name"]} {p["version"]} ({p["license"]}), by {", ".join(p["authors"]) or "its authors"}'
               for p in bare]
    at = out.index(index[-1]) + 1
    out[at:at] = ["", "These crates ship no licence file; their declared licence applies, with the", "texts given below:", *listing]
    (ROOT / "THIRD_PARTY_LICENSES.txt").write_text("\n".join(out), encoding="utf-8")
    print(f"{len(packages)} crates, {len(texts)} licence texts, {len(bare)} crates without a licence file")


main()
