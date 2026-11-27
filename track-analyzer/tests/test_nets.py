"""The model graphs on the TensorFlow 2.15 C library (crates/nets, docs/RUST.md stage 2) against Python TensorFlow,
bit for bit, on small graphs made here: a dense layer with a softmax and a convolution on a 4-D input (the shapes
EffNet and MAEST take), each with two outputs. Skipped when the installed track_analyzer_dsp was built without it (the
release wheels; scripts/dsp-rust-mac.sh builds it). The real models are checked by dsp/check.py --steps nets."""

import numpy as np
import pytest

from dj_track_analyzer import analysis as a

pytestmark = pytest.mark.skipif(not hasattr(a.dsp(), "TfSession"), reason="track_analyzer_dsp has no TensorFlow C")


def _same(x, y) -> bool:
    x, y = np.asarray(x, np.float32), np.asarray(y, np.float32)
    return x.shape == y.shape and np.array_equal(x.view(np.uint32), y.view(np.uint32))


@pytest.fixture(scope="module")
def graphs(tmp_path_factory):
    """(dense.pb, conv.pb): frozen graphs with random weights, made with Python TensorFlow."""
    tf = a.tensorflow()
    rng = np.random.default_rng(7)
    out = []
    for kind in ("dense", "conv"):
        g = tf.Graph()
        with g.as_default():
            if kind == "dense":
                x = tf.compat.v1.placeholder(tf.float32, (None, 96), name="model/Placeholder")
                h = tf.nn.relu(tf.matmul(x, tf.constant(rng.standard_normal((96, 200)).astype(np.float32))))
                logits = tf.matmul(h, tf.constant(rng.standard_normal((200, 10)).astype(np.float32)))
                tf.nn.softmax(logits, name="model/Softmax")
                tf.identity(h, name="model/Embeddings")
            else:
                x = tf.compat.v1.placeholder(tf.float32, (None, 64, 96), name="melspectrogram")
                c = tf.nn.conv2d(x[..., None], tf.constant(rng.standard_normal((3, 3, 1, 8)).astype(np.float32)), 1, "SAME")
                tf.reduce_mean(c, axis=[1, 2], name="PartitionedCall/Identity_7")
                tf.sigmoid(tf.reduce_sum(c, axis=[1, 2, 3]), name="PartitionedCall/Identity_13")
        pb = tmp_path_factory.mktemp("nets") / f"{kind}.pb"
        pb.write_bytes(g.as_graph_def().SerializeToString())
        out.append(pb)
    return out


def test_runtime():
    assert a.nets_runtime() == "Rust (TensorFlow C 2.15.0)"
    assert a.dsp().tf_version() == a.TF_VERSION


@pytest.mark.parametrize("rows", [1, 2, 63, 64, 65, 129, 300])
def test_head(graphs, rows):
    x = np.random.default_rng(rows).standard_normal((rows, 96)).astype(np.float32)
    for out in ("model/Softmax", "model/Embeddings:0"):
        rust = a.Head(graphs[0], input="model/Placeholder", output=out)
        assert isinstance(rust._sess, a._RustSession)
        py = a.Head(graphs[0], input="model/Placeholder", output=out, python_tf=True)
        got = rust(x)
        assert got.flags.writeable and _same(got, py(x))


def test_graph_two_outputs(graphs):
    outs = ["PartitionedCall/Identity_13", "PartitionedCall/Identity_7"]
    rust = a.Graph(graphs[1], ["melspectrogram"], outs)
    py = a.Graph(graphs[1], ["melspectrogram"], outs, python_tf=True)
    for n in (1, 3):  # fed as (n, 1, 64, 96), as MAEST and EffNet are: size-1 axes after the batch dropped
        feed = {"melspectrogram": np.random.default_rng(n).standard_normal((n, 1, 64, 96)).astype(np.float32)}
        got, want = rust.run(feed), py.run(feed)
        assert [got[o].shape for o in outs] == [(n, 1, 1, 1), (n, 1, 1, 8)]
        assert all(_same(got[o], want[o]) for o in outs)


def test_errors(graphs, tmp_path):
    with pytest.raises(FileNotFoundError):
        a.Head(tmp_path / "missing.pb", input="model/Placeholder", output="model/Softmax")
    (tmp_path / "junk.pb").write_bytes(b"not a graph")
    with pytest.raises(RuntimeError, match="not a graph"):
        a.Head(tmp_path / "junk.pb", input="model/Placeholder", output="model/Softmax")
    head = a.Head(graphs[0], input="model/Placeholder", output="model/Nope")
    with pytest.raises(RuntimeError, match="no operation"):
        head(np.zeros((2, 96), np.float32))
    head = a.Head(graphs[0], input="model/Placeholder", output="model/Softmax")
    with pytest.raises(RuntimeError, match="run"):  # wrong width: TensorFlow's own shape check
        head(np.zeros((2, 95), np.float32))
    with pytest.raises(RuntimeError, match="empty input"):
        head(np.zeros((0, 96), np.float32))
