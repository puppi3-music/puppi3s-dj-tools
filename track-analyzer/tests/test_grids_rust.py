"""crates/app's grids.rs (docs/RUST.md stage 14-3a-2) keeps scipy's butter sections and sosfilt_zi for
gridfix._envelope as constants (its rate is always 44.1 kHz): they must be the doubles this scipy makes."""

import re
import sys
from pathlib import Path

import numpy as np
from scipy.signal import butter, sosfilt_zi

SRC = Path(__file__).resolve().parents[1] / "crates/app/src/grids.rs"


def _const(text: str, name: str) -> np.ndarray:
    m = re.search(rf"const {name}: \w+ = \[(.*?)\n\];", text, flags=re.S)
    assert m, name
    rows = re.findall(r"\[([^\[\]]+)\]", m.group(1))
    return np.array([[float(v) for v in r.split(",") if v.strip()] for r in rows])


def test_envelope_filters_are_scipys():
    text = SRC.read_text(encoding="utf-8")
    for name, band in (("LOW", [100, 400]), ("HIGH", [2000, 8000])):
        sos = butter(4, band, "bandpass", fs=44100, output="sos")
        for got, want, what in ((_const(text, name), sos, name), (_const(text, name + "_ZI"), sosfilt_zi(sos), name + "_ZI")):
            if sys.platform == "darwin":  # the doubles the Mac's scipy makes (Accelerate's LAPACK), where the gate runs
                assert np.array_equal(got, want), what
            else:  # another LAPACK (OpenBLAS) rounds butter's roots differently in the last bits: the same design
                np.testing.assert_allclose(got, want, rtol=1e-12, atol=1e-15, err_msg=what)
