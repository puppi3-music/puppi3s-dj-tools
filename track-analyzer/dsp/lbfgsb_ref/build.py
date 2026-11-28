"""scipy 1.17.1's own L-BFGS-B C code (scipy/optimize/__lbfgsb.c), built with the reference BLAS in blas.c, for
check_train.py: the Rust port (crates/ml/src/lbfgsb.rs) must match this build bit for bit.

scipy's macOS wheel links Accelerate, whose ddot/dnrm2/dpotrf summation order is its own, so on long runs the wheel
and any other build part by rounding; with the BLAS fixed, what is left to compare is the port itself and where
clang fuses `a + b*c` (`-ffp-contract=on`, clang's default and scipy's macOS build). The sdist is fetched once into
target/lbfgsb-ref (sha256 checked) and only __lbfgsb.c is taken from it.

    minimize(fun, x0, **options)   _minimize_lbfgsb's loop on that build: (x, f, nit, nfev, status)
"""

from __future__ import annotations

import ctypes
import hashlib
import shutil
import subprocess
import tarfile
import urllib.request
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
OUT = HERE.parents[1] / "target" / "lbfgsb-ref"
SDIST = ("https://files.pythonhosted.org/packages/7a/97/5a3609c4f8d58b039179648e62dd220f89864f56f7357f5d4f45c29eb2cc/"
         "scipy-1.17.1.tar.gz")
SHA256 = "95d8e012d8cb8816c226aef832200b1d45109ed4464303e997c5b13122b297c0"
MEMBER = "scipy-1.17.1/scipy/optimize/__lbfgsb.c"
_lib = None


def library() -> ctypes.CDLL:
    """The built library, building it first if needed (needs the network once, and a C compiler)."""
    global _lib
    if _lib is not None:
        return _lib
    so = OUT / "liblbfgsb_ref.so"
    if not so.exists():
        OUT.mkdir(parents=True, exist_ok=True)
        src = OUT / "__lbfgsb.c"
        if not src.exists():
            tgz = OUT / "scipy-1.17.1.tar.gz"
            if not tgz.exists():
                with urllib.request.urlopen(SDIST) as r, open(tgz.with_suffix(".part"), "wb") as f:
                    shutil.copyfileobj(r, f)
                tgz.with_suffix(".part").rename(tgz)
            if hashlib.sha256(tgz.read_bytes()).hexdigest() != SHA256:
                raise RuntimeError(f"{tgz} is not scipy 1.17.1's sdist (sha256 differs): delete it and rerun")
            with tarfile.open(tgz) as t:
                src.write_bytes(t.extractfile(MEMBER).read())
        shutil.copy(HERE / "lbfgsb_stub.h", OUT / "__lbfgsb.h")
        cc = shutil.which("cc") or shutil.which("clang") or shutil.which("gcc")
        if not cc:
            raise RuntimeError("no C compiler (cc) to build scipy's L-BFGS-B")
        subprocess.run([cc, "-O2", "-ffp-contract=on", "-shared", "-fPIC", "-o", str(so), str(src),
                        str(HERE / "blas.c"), "-lm"], check=True, cwd=OUT, capture_output=True)
    lib = ctypes.CDLL(str(so))
    D, I = np.ctypeslib.ndpointer(np.float64, flags="C"), np.ctypeslib.ndpointer(np.int32, flags="C")
    lib.setulb.argtypes = [ctypes.c_int, ctypes.c_int, D, D, D, I, D, D, ctypes.c_double, ctypes.c_double, D, I, I,
                           I, I, D, ctypes.c_int, I]
    lib.setulb.restype = None
    _lib = lib
    return lib


def minimize(fun, x0, maxcor=10, ftol=2.2204460492503131e-09, gtol=1e-5, maxiter=15000, maxfun=15000, maxls=20):
    """scipy's _minimize_lbfgsb with no bounds, ScalarFunction's cache included (a point equal to the last one
    evaluated is not evaluated again): (x, f, nit, nfev, status)."""
    lib = library()
    n, m = len(x0), maxcor
    x = np.array(x0, dtype=np.float64)
    last = {"x": x.copy(), "nfev": 1}
    last["f"], last["g"] = fun(x.copy())

    def fg(x):
        if not np.array_equal(x, last["x"]):
            last["x"] = x.copy()
            last["f"], last["g"] = fun(x.copy())
            last["nfev"] += 1
        return last["f"], np.array(last["g"], dtype=np.float64)

    f, g = np.zeros(1), np.zeros(n)
    lo, hi, nbd = np.zeros(n), np.zeros(n), np.zeros(n, np.int32)
    wa = np.zeros(2 * m * n + 5 * n + 11 * m * m + 8 * m)
    iwa, task, ln_task = np.zeros(3 * n, np.int32), np.zeros(2, np.int32), np.zeros(2, np.int32)
    lsave, isave, dsave = np.zeros(4, np.int32), np.zeros(44, np.int32), np.zeros(29)
    nit = 0
    while True:
        lib.setulb(n, m, x, lo, hi, nbd, f, g, ftol / np.finfo(float).eps, gtol, wa, iwa, task, lsave, isave, dsave,
                   maxls, ln_task)
        if task[0] == 3:
            fv, gv = fg(x)
            f[0], g[:] = fv, gv
        elif task[0] == 1:
            nit += 1
            if nit >= maxiter:
                task[0], task[1] = 5, 504
            elif last["nfev"] > maxfun:
                task[0], task[1] = 5, 502
        else:
            break
    status = 0 if task[0] == 4 else (1 if last["nfev"] > maxfun or nit >= maxiter else 2)
    return x, float(f[0]), nit, last["nfev"], status
