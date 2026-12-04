"""Export Demucs htdemucs to ONNX for the Rust side (docs/RUST.md stage 8b).

The STFT and iSTFT stay outside the graph (torch.stft with complex numbers does not export): the graph takes one
7.8 s chunk as it reaches HTDemucs.forward and its spectrogram as complex-as-channels, and returns the two branches
before they are summed. The caller does what HTDemucs.forward does around them:

    mix   (1, 2, 343980)        the chunk (apply_model's chunking, normalized by the caller as cues.demucs_stems does)
    spec  (1, 4, 2048, 336)     _spec(mix) as _magnitude packs it: channels [L.re, L.im, R.re, R.im]
    -> freq (1, 4, 4, 2048, 336)  per stem, the same packing: _mask then _ispec(freq, 343980) gives the freq branch
    -> time (1, 4, 2, 343980)     the time branch; the stems are time + ispec(freq)

Stems in model.sources order: drums, bass, other, vocals.

    python dsp/demucs_export.py OUT.onnx
"""

import sys

import torch
from torch import nn


class Core(nn.Module):
    """HTDemucs.forward between _magnitude and _mask (demucs 4.0.1, eval, cac=True)."""

    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, mix, spec):
        m = self.m
        x = spec
        B, C, Fq, T = x.shape
        mean = x.mean(dim=(1, 2, 3), keepdim=True)
        std = x.std(dim=(1, 2, 3), keepdim=True)
        x = (x - mean) / (1e-5 + std)
        xt = mix
        meant = xt.mean(dim=(1, 2), keepdim=True)
        stdt = xt.std(dim=(1, 2), keepdim=True)
        xt = (xt - meant) / (1e-5 + stdt)
        saved, saved_t, lengths, lengths_t = [], [], [], []
        for idx, encode in enumerate(m.encoder):
            lengths.append(x.shape[-1])
            inject = None
            if idx < len(m.tencoder):
                lengths_t.append(xt.shape[-1])
                tenc = m.tencoder[idx]
                xt = tenc(xt)
                if not tenc.empty:
                    saved_t.append(xt)
                else:
                    inject = xt
            x = encode(x, inject)
            if idx == 0 and m.freq_emb is not None:
                frs = torch.arange(x.shape[-2], device=x.device)
                emb = m.freq_emb(frs).t()[None, :, :, None].expand_as(x)
                x = x + m.freq_emb_scale * emb
            saved.append(x)
        assert m.crosstransformer
        if m.bottom_channels:
            b, c, f, t = x.shape
            x = m.channel_upsampler(x.reshape(b, c, f * t)).reshape(b, -1, f, t)
            xt = m.channel_upsampler_t(xt)
        x, xt = m.crosstransformer(x, xt)
        if m.bottom_channels:
            x = m.channel_downsampler(x.reshape(b, -1, f * t)).reshape(b, -1, f, t)
            xt = m.channel_downsampler_t(xt)
        for idx, decode in enumerate(m.decoder):
            x, pre = decode(x, saved.pop(-1), lengths.pop(-1))
            offset = m.depth - len(m.tdecoder)
            if idx >= offset:
                tdec = m.tdecoder[idx - offset]
                length_t = lengths_t.pop(-1)
                if tdec.empty:
                    xt, _ = tdec(pre[:, :, 0], None, length_t)
                else:
                    xt, _ = tdec(xt, saved_t.pop(-1), length_t)
        S = len(m.sources)
        x = x.view(B, S, -1, Fq, T) * std[:, None] + mean[:, None]
        xt = xt.view(B, S, -1, mix.shape[-1]) * stdt[:, None] + meant[:, None]
        return x, xt


def model():
    from demucs.pretrained import get_model

    bag = get_model("htdemucs")
    assert len(bag.models) == 1 and all(w == 1 for w in bag.weights[0]), bag.weights
    m = bag.models[0].eval()
    assert m.cac and m.use_train_segment and m.nfft == 4096 and m.hop_length == 1024 and m.samplerate == 44100
    return m


def main(out: str) -> None:
    m = model()
    n = int(m.segment * m.samplerate)
    mix = torch.randn(1, 2, n)
    spec = m._magnitude(m._spec(mix))
    torch.backends.mha.set_fastpath_enabled(False)  # the fused attention op has no ONNX export; same maths
    with torch.no_grad():
        torch.onnx.export(Core(m), (mix, spec), out, input_names=["mix", "spec"], output_names=["freq", "time"],
                          opset_version=17, dynamo=False)
    print(out, n, tuple(spec.shape), list(m.sources))


if __name__ == "__main__":
    main(sys.argv[1])
