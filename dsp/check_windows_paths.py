"""Windows only (CI, docs/RUST.md stage 15-4c): crates/library pathpy.rs's Windows path rules against this machine's
Python 3.11 on a real folder tree: ntpath.splitdrive / normpath (the C nt._path_normpath) / join / isabs / split /
realpath / normcase (LCMapStringEx), str(PureWindowsPath(p)), .parent, .name and str(Path(p).resolve()), through a
junction, a symbolic link (when this account may make one), a dangling link, other case, "..", "/" and missing parts.

    python dsp/check_windows_paths.py      (Python 3.11, from the repo's root; builds and runs pathpy's nt_rules_dump)
"""

import ntpath
import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path, PureWindowsPath

ROOT = Path(__file__).resolve().parents[1]
CRATE = ROOT / "crates" / "library"


def tree(base: Path) -> list[str]:
    """The folder tree; the names a case is built from."""
    sub = base / "Sub Dir"
    sub.mkdir(parents=True)
    (sub / "Track.MP3").write_bytes(b"x")
    (base / "x.txt").write_bytes(b"x")
    names = ["Sub Dir", "SUB DIR", "sub dir", "Track.MP3", "track.mp3", "x.txt", "missing", "..", ".", "", "ǅ", "Σa"]
    r = subprocess.run(["cmd", "/c", "mklink", "/J", str(base / "J"), str(sub)], capture_output=True)
    if r.returncode == 0:
        names += ["J", "j"]
    else:
        print("no junction:", r.stdout, r.stderr)
    try:
        os.symlink(sub, base / "L", target_is_directory=True)
        os.symlink(base / "nowhere", base / "D")
        os.symlink("Sub Dir", base / "R", target_is_directory=True)  # relative
        names += ["L", "l", "D", "R"]
    except OSError as e:
        print("no symbolic links:", e)
    return names


def cases(base: Path, names: list[str]) -> list[str]:
    rnd = random.Random(15)
    out = {str(base), str(base).lower(), str(base).upper(), "nul", "NUL", "C:", "C:\\", "\\\\?\\" + str(base),
           "\\\\?\\" + str(base / "Sub Dir" / ".." / "x.txt"), "Sub Dir", "..\\..", ".", "", "ǅ ẞ İ Σ ς Å ﬁ ⅻ Ⅻ"}
    for _ in range(3000):
        parts = [rnd.choice(names) for _ in range(rnd.randint(1, 4))]
        sep = rnd.choice(["\\", "/"])
        out.add(sep.join([str(base), *parts]))
        if rnd.random() < 0.1:
            out.add(sep.join(parts))  # relative: against the working folder
    return sorted(out)


def py_err(e: BaseException) -> str:
    return f"ERR{e.winerror}" if getattr(e, "winerror", None) else "ERR"


def want(a: str, b: str) -> list[str]:
    def t(f):
        try:
            return str(f())
        except Exception as e:  # noqa: BLE001
            return py_err(e)
    return [*ntpath.splitdrive(a), "", ntpath.normpath(a), ntpath.join(a, b), str(ntpath.isabs(a)).lower(),
            *ntpath.split(a), t(lambda: PureWindowsPath(a)), t(lambda: PureWindowsPath(a).parent),
            t(lambda: PureWindowsPath(a).name), t(lambda: ntpath.realpath(a)), ntpath.normcase(a),
            t(lambda: Path(a).resolve())]


NAMES = ["splitdrive0", "splitdrive1", "normpath_py", "normpath", "join", "isabs", "split0", "split1", "str", "parent",
         "name", "realpath", "normcase", "resolve"]


def main() -> int:
    if sys.platform != "win32":
        print("Windows only")
        return 2
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "Mixed Case"
        lines = cases(base, tree(base))
        f_in, f_out = Path(tmp) / "cases.txt", Path(tmp) / "out.txt"
        f_in.write_text("".join(f"{a}\tx\n" for a in lines), encoding="utf-8")
        env = {**os.environ, "NT_CASES": str(f_in), "NT_OUT": str(f_out), "NT_REAL": "1"}
        r = subprocess.run(["cargo", "test", "--release", "-q", "-p", "library", "--lib", "nt_rules_dump", "--",
                            "--ignored"], cwd=ROOT, env=env)
        if r.returncode:
            return r.returncode
        got = f_out.read_text(encoding="utf-8").split("\n")[:-1]
        os.chdir(CRATE)  # cargo runs the test there: relative cases resolve against it
        bad: dict[str, list] = {}
        for a, row in zip(lines, got):
            w = [x.replace("\\", "/").replace("\n", "\\n").replace("\t", "\\t") for x in want(a, "x")]
            g = row.split("\t")
            for n, x, y in zip(NAMES, w, g):
                if n == "normpath_py":
                    continue  # ntpath.py's own normpath: Windows' Python doesn't use it (checked on every OS)
                same = x == y or (x.startswith("ERR") and y.startswith("ERR") and (x == "ERR" or x == y.split(" ")[0]))
                if not same:
                    bad.setdefault(n, []).append((a, x, y))
        print(len(lines), "cases")
        for n, v in bad.items():
            print(n, len(v), *v[:5], sep="\n  ")
        print("all identical" if not bad else "DIFFERENCES")
        return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
