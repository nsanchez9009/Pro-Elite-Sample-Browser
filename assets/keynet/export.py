"""Writes keynet.bin (and test fixtures) from MusicalKeyCNN's keynet.pt.

  python export.py path/to/MusicalKeyCNN    (needs torch, librosa, numpy)

keynet.bin: for conv1..conv9, batch norm folded in, float32 little-endian:
weights [out][in][kh][kw], then bias [out].
"""
import sys
from pathlib import Path

import numpy as np
import torch

net = Path(sys.argv[1])
here = Path(__file__).resolve().parent
fixtures = here.parent.parent / "src/analysis/keynet/testdata"
sys.path.append(str(net))
from model import KeyNet  # noqa: E402

state = torch.load(net / "checkpoints/keynet.pt", map_location="cpu", weights_only=True)
model = KeyNet()
model.load_state_dict(state)
model.eval()

out = []
for i in range(1, 10):
    block = getattr(model, f"conv{i}")
    w = block.conv.weight.detach().double()
    bn = block.bn
    scale = bn.weight.detach().double() / torch.sqrt(bn.running_var.double() + bn.eps)
    out.append((w * scale[:, None, None, None]).numpy().ravel())
    out.append((bn.bias.detach().double() - bn.running_mean.double() * scale).numpy())
(here / "keynet.bin").write_bytes(np.concatenate(out).astype("<f4").tobytes())

# Fixture: A minor-ish chord (A2 A3 C4 E4 A4), 10 s at 44.1 kHz. Rust builds the same signal.
import librosa  # noqa: E402

sr = 44100
t = np.arange(sr * 10) / sr
y = sum(a * np.sin(2 * np.pi * f * t) for f, a in
        [(110.0, .4), (220.0, .3), (261.6256, .25), (329.6276, .25), (440.0, .1)])
y = (y * 0.5).astype(np.float32)
spec = np.log1p(np.abs(librosa.cqt(y, sr=sr, hop_length=8820, n_bins=105, bins_per_octave=24, fmin=65)))
(fixtures / "chord_cqt.f32").write_bytes(spec.astype("<f4").tobytes())
with torch.no_grad():
    logits = model(torch.tensor(spec[:, 0:-2], dtype=torch.float32)[None, None])[0]
(fixtures / "chord_logits.f32").write_bytes(logits.numpy().astype("<f4").tobytes())
print("classes", int(logits.argmax()), "cqt", spec.shape)
