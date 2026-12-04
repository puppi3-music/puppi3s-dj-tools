"""Write licenses/THIRD-PARTY-RUST.md: the licence of every Rust crate built into the dj-track-analyzer binary.

Run from the repo's root after changing dependencies: `python3 scripts/gen_third_party.py`. Needs cargo (reads the
crates' sources from cargo's registry). The crates are crates/app's normal and build dependencies with the release
features (`tf`), for every system (`cargo tree --target all`), so Windows' OpenSSL build counts too; dev-dependencies
(tests only) don't. For crates offered under "MIT OR Apache-2.0" we use them under MIT.
"""
import glob
import json
import os
import subprocess

# libraries in a crate's own sources, built into the program with it: their licence too
BUNDLED = {"libsqlite3-sys": ["sqlcipher/LICENSE"], "openssl-src": ["openssl/LICENSE.txt"]}

tree = subprocess.check_output(
    ["cargo", "tree", "-p", "app", "--features", "tf", "-e", "normal,build", "--target", "all", "--locked",
     "--prefix", "none", "--format", "{p}"], text=True)
used = set()
for line in tree.splitlines():
    name, version = line.split()[:2]
    used.add((name, version.lstrip("v")))
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"]))
out = [
    "# Rust crates in the dj-track-analyzer program",
    "",
    "The program includes code from these crates (some are only used while building it). Their licences follow.",
    "Crates offered under a choice of MIT or Apache-2.0 are used here under MIT. Made by `scripts/gen_third_party.py`.",
    "",
    "| Crate | Version | Licence |",
    "|---|---|---|",
]
texts = []
missing = []
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["source"] is None or (p["name"], p["version"]) not in used:  # our own crates, or not in the binary
        continue
    out.append(f"| [{p['name']}](https://crates.io/crates/{p['name']}) | {p['version']} | {p['license']} |")
    d = os.path.dirname(p["manifest_path"])
    files = [f for f in ("LICENSE-MIT", "LICENSE.txt", "LICENSE", "LICENSE-UNICODE") if os.path.exists(os.path.join(d, f))]
    if not files:
        files = sorted(os.path.basename(f) for f in glob.glob(os.path.join(d, "LICEN[CS]E*")) + glob.glob(os.path.join(d, "COPYING*")))
    if not files:  # a package without its licence file (binrw): name it and where the text is
        missing.append(p["name"])
        texts.append(f"## {p['name']} {p['version']}\n\nThe crate's package has no licence file. Its licence is {p['license']}, "
                     f"as given in its Cargo.toml; the text is in its repository: {p.get('repository') or 'crates.io'}\n")
    files += [f for f in BUNDLED.get(p["name"], []) if os.path.exists(os.path.join(d, f))]
    for f in files:
        with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
            texts.append(f"## {p['name']} {p['version']}: {f}\n\n```text\n{fh.read().strip()}\n```\n")
out += ["", *texts]
with open("licenses/THIRD-PARTY-RUST.md", "w", encoding="utf-8") as fh:
    fh.write("\n".join(out))
print(sum(l.startswith("| [") for l in out), "crates,", len(texts), "licence texts written; no licence file in:", ", ".join(missing) or "none")
