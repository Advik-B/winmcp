# /// script
# requires-python = ">=3.11,<3.14"
# dependencies = [
#   "torch==2.8.*",
#   "onnx>=1.18",
#   "onnxruntime>=1.22",
#   "numpy>=2",
#   "pillow>=11",
# ]
# ///
"""Export the UI box detector to ONNX, once, at dev time.

The detector is OmniParser v2's icon_detect_v3, which ships only as
TorchScript. WinMCP runs ONNX through ONNX Runtime and never Python, so this
script turns the pinned .pt into .tools/omniparser-detect/icon_detect_v3.onnx.

The exported graph takes a 1x3xHxW RGB image in 0..1, with H and W multiples
of 32 and at most 1280 (the image fits in the model card's 1280 square, padded
on grey 114 at the bottom and right only up to the next multiple of 32). It
returns [N, 5] rows of x1, y1, x2, y2, score in input pixels. A smaller input
runs faster, so a small re-mapped patch costs little. Thresholds and NMS stay
in Rust.

uv run tools/export_detector.py           export if the .pt changed
uv run tools/export_detector.py --force   export again anyway
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path

import numpy as np
import torch
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
DIR = ROOT / ".tools" / "omniparser-detect"
PT = DIR / "model.pt"
ONNX = DIR / "icon_detect_v3.onnx"
STAMP = DIR / "export.stamp"

IMGSZ = 1280
OPSET = 17


def level(logits: torch.Tensor, ltrb: torch.Tensor, stride: int) -> torch.Tensor:
    """One stride's maps as [H * W, 5] rows. Each grid cell's centre is at
    index + 0.5, and the four box channels are distances to the left, top,
    right and bottom edges, in cells. The grid size comes from the maps, so
    the input size can vary."""
    cls = logits.sigmoid()[0, 0]  # [H, W]
    box = ltrb[0]  # [4, H, W]
    h = cls.shape[0]
    w = cls.shape[1]
    grid = torch.meshgrid(
        torch.arange(h, dtype=torch.float32),
        torch.arange(w, dtype=torch.float32),
        indexing="ij",
    )
    cx = grid[1] + 0.5
    cy = grid[0] + 0.5
    x1 = (cx - box[0]) * stride
    y1 = (cy - box[1]) * stride
    x2 = (cx + box[2]) * stride
    y2 = (cy + box[3]) * stride
    return torch.stack([x1, y1, x2, y2, cls], dim=-1).reshape(-1, 5)


class Decoded(torch.nn.Module):
    """The TorchScript model plus the model card's decode, so the graph
    returns boxes and scores, not raw per-stride maps.

    It is scripted, not traced: the exporter cannot trace a Python module that
    calls a TorchScript one. TorchScript cannot index a tuple with a loop
    variable, so the three strides are written out."""

    def __init__(self, model: torch.nn.Module):
        super().__init__()
        self.model = model

    def forward(self, image: torch.Tensor) -> torch.Tensor:
        c8, b8, c16, b16, c32, b32 = self.model(image)
        return torch.cat([level(c8, b8, 8), level(c16, b16, 16), level(c32, b32, 32)], dim=0)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def sample(width: int, height: int) -> torch.Tensor:
    """A fake app: a few buttons and a field on a light background, fitted and
    padded to a width x height input like the real ones."""
    img = Image.new("RGB", (1200, 800), (240, 240, 240))
    draw = ImageDraw.Draw(img)
    for i in range(4):
        x = 40 + i * 150
        draw.rounded_rectangle((x, 40, x + 120, 80), 6, fill=(0, 120, 215))
        draw.text((x + 30, 52), f"Button {i}", fill=(255, 255, 255))
    draw.rectangle((40, 120, 700, 150), outline=(120, 120, 120), fill=(255, 255, 255))
    draw.text((50, 128), "Search", fill=(90, 90, 90))
    scale = min(width / img.width, height / img.height)
    resized = img.resize((round(img.width * scale), round(img.height * scale)), Image.BILINEAR)
    canvas = Image.new("RGB", (width, height), (114, 114, 114))
    canvas.paste(resized, (0, 0))
    return torch.from_numpy(np.array(canvas)).permute(2, 0, 1).float()[None] / 255.0


def export(force: bool) -> int:
    if not PT.is_file():
        print(f"error: {PT.relative_to(ROOT)} is missing, run: uv run tools/fetch.py", file=sys.stderr)
        return 1
    pt_sha = sha256(PT)
    want = {"pt_sha256": pt_sha, "opset": OPSET, "imgsz": IMGSZ, "dynamic": True}
    if not force and ONNX.is_file() and STAMP.is_file():
        try:
            if json.loads(STAMP.read_text(encoding="utf-8")) == want:
                print("the detector is up to date")
                return 0
        except ValueError:
            pass

    # torch.jit.load runs TorchScript, not arbitrary pickled Python. Never
    # torch.load this file.
    model = torch.jit.load(str(PT), map_location="cpu").eval()
    wrapped = torch.jit.script(Decoded(model).eval())
    x = sample(IMGSZ, IMGSZ)
    with torch.no_grad():
        raw = model(x)
        print("raw outputs:", [tuple(t.shape) for t in raw])

    tmp = ONNX.with_suffix(".onnx.tmp")
    with torch.no_grad():
        torch.onnx.export(
            wrapped,
            (x,),
            str(tmp),
            dynamo=False,
            opset_version=OPSET,
            input_names=["image"],
            output_names=["boxes"],
            dynamic_axes={"image": {2: "height", 3: "width"}, "boxes": {0: "rows"}},
        )

    import onnx
    import onnxruntime as ort

    onnx.checker.check_model(str(tmp))
    sess = ort.InferenceSession(str(tmp), providers=["CPUExecutionProvider"])
    # the square from the model card, a wide window, and a small patch
    for width, height in [(IMGSZ, IMGSZ), (IMGSZ, 864), (320, 160)]:
        x = sample(width, height)
        with torch.no_grad():
            ref = wrapped(x).numpy()
        got = sess.run(None, {"image": x.numpy()})[0]
        if got.shape != ref.shape:
            tmp.unlink()
            print(f"error: at {width}x{height} ONNX gives {got.shape}, TorchScript {ref.shape}", file=sys.stderr)
            return 1
        score_diff = float(np.abs(got[:, 4] - ref[:, 4]).max())
        live = ref[:, 4] > 0.05
        box_diff = float(np.abs(got[live, :4] - ref[live, :4]).max()) if live.any() else 0.0
        print(f"parity at {width}x{height}: {int(live.sum())} boxes over 0.05, max score diff {score_diff:.2e}, max box diff {box_diff:.3f} px")
        if score_diff > 1e-3 or box_diff > 0.5:
            tmp.unlink()
            print("error: the ONNX export does not match TorchScript", file=sys.stderr)
            return 1

    tmp.replace(ONNX)
    STAMP.write_text(json.dumps(want) + "\n", encoding="utf-8")
    print(f"wrote {ONNX.relative_to(ROOT)}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Export the UI box detector to ONNX.")
    parser.add_argument("--force", action="store_true", help="export even if up to date")
    return export(parser.parse_args().force)


if __name__ == "__main__":
    sys.exit(main())
