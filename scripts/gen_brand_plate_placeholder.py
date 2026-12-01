#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2025-2026 Francis Secada
"""Blender-free FALLBACK generator for the brushed-brass brand plate PNGs.

The real art is rendered by scripts/render_brand_plate.py (Blender); use this only when
Blender is unavailable. Same file names and pixel size, so either source drops in:
the three PNGs in assets/ui/ are the only interface (same file names, same
pixel size) and nothing in the Rust code changes.

Deterministic (fixed seed), so re-running it produces byte-identical files.

Usage:  python scripts/gen_brand_plate_placeholder.py [out_dir]
Needs:  pillow, numpy
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

# Plate is ~230x45 css px at 100% zoom (aspect ~5.1). 768x150 covers the 200% zoom
# step at the 2x scale factor with headroom. Keep in sync with PLATE_SIZE in
# src/ui_assets.rs tests (they check the PNG headers against it).
WIDTH, HEIGHT = 768, 150
SEED = 20261129

# state -> (brightness multiplier, specular strength). Mirrors the old flat fills:
# normal #c8a04a, hover #e8c878, active #b89040.
STATES = {
    "brand_plate": (1.00, 0.55),
    "brand_plate_hover": (1.18, 0.75),
    "brand_plate_active": (0.92, 0.45),
}
BRASS = np.array([200.0, 160.0, 74.0])  # #c8a04a


def brushed_noise(rng: np.random.Generator) -> np.ndarray:
    """Horizontal brushing: per-row noise smeared along x, plus a little fine grain."""
    rows = rng.normal(0.0, 1.0, (HEIGHT, WIDTH))
    kernel = np.ones(96) / 96.0
    smeared = np.stack([np.convolve(r, kernel, mode="same") for r in rows])
    smeared /= smeared.std() + 1e-9
    grain = rng.normal(0.0, 1.0, (HEIGHT, WIDTH)) * 0.15
    return smeared * 0.85 + grain


def render(brightness: float, spec: float, noise: np.ndarray) -> Image.Image:
    y = np.linspace(0.0, 1.0, HEIGHT)[:, None]
    x = np.linspace(0.0, 1.0, WIDTH)[None, :]
    # Vertical bevel: bright top edge, dark bottom edge.
    shade = 1.08 - 0.30 * y
    # Soft horizontal specular band drifting across the plate.
    band = np.exp(-(((x - 0.32) / 0.22) ** 2)) * np.exp(-(((y - 0.30) / 0.45) ** 2))
    # Vignette so the edges settle toward the CSS border.
    vignette = 1.0 - 0.18 * (((x - 0.5) * 2.0) ** 4)
    lum = shade * vignette * (1.0 + 0.045 * noise) + spec * 0.35 * band
    rgb = BRASS[None, None, :] * (lum * brightness)[:, :, None]
    # Pull highlights toward a warm white, like polished metal.
    over = np.clip(rgb - 235.0, 0.0, None)
    rgb = rgb + over * np.array([0.25, 0.35, 0.8])
    rgb = np.clip(rgb, 0.0, 255.0).astype(np.uint8)
    return Image.fromarray(rgb, "RGB")


def main() -> None:
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent / "assets" / "ui"
    out.mkdir(parents=True, exist_ok=True)
    noise = brushed_noise(np.random.default_rng(SEED))
    for name, (brightness, spec) in STATES.items():
        path = out / f"{name}.png"
        render(brightness, spec, noise).save(path, optimize=True)
        print(f"{path}  {WIDTH}x{HEIGHT}  {path.stat().st_size} bytes")


if __name__ == "__main__":
    main()
