# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2025-2026 Francis Secada
"""Render the brushed-brass brand plate PNGs with Blender (Phase 5).

Replaces the placeholder art from gen_brand_plate_placeholder.py. Same file names and
pixel size, so no Rust changes are needed.

Usage (from the repo root):
    blender -b -P scripts/render_brand_plate.py -- [--out assets/ui] [--samples 128]

Deterministic: Cycles CPU with a fixed seed and no denoiser noise differences between
runs on the same Blender version. Three states are rendered:
    brand_plate         resting
    brand_plate_hover   brighter, stronger highlight
    brand_plate_active  darker, highlight swung to the other side (pressed in)

The plate fills the whole frame (no transparent border) because CSS draws its own
border and corner radius on top. Keep WIDTH/HEIGHT in sync with PLATE_SIZE in
src/ui_assets.rs tests.
"""
import sys
from pathlib import Path

import bpy

WIDTH, HEIGHT = 768, 150
SEED = 20261129
BRASS = (0.78, 0.50, 0.16, 1.0)  # linear; reads as ~#c8a04a under the lighting below

# state -> (key light energy W, key light x offset, brass brightness, roughness)
STATES = {
    "brand_plate": (105.0, -1.6, 0.92, 0.38),
    "brand_plate_hover": (165.0, -1.6, 1.05, 0.34),
    "brand_plate_active": (58.0, 2.4, 0.78, 0.42),
}


def parse_args():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    out = Path("assets/ui")
    samples = 128
    i = 0
    while i < len(argv):
        if argv[i] == "--out":
            out = Path(argv[i + 1])
            i += 2
        elif argv[i] == "--samples":
            samples = int(argv[i + 1])
            i += 2
        else:
            raise SystemExit(f"unknown argument {argv[i]}")
    return out, samples


def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    return bpy.context.scene


def build_material(brightness, roughness):
    mat = bpy.data.materials.new("brushed_brass")
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
    texco = nt.nodes.new("ShaderNodeTexCoord")

    # Horizontal brushing: noise stretched hard along X.
    mapping = nt.nodes.new("ShaderNodeMapping")
    mapping.inputs["Scale"].default_value = (1.4, 55.0, 1.0)
    streak = nt.nodes.new("ShaderNodeTexNoise")
    streak.inputs["Scale"].default_value = 1.0
    streak.inputs["Detail"].default_value = 6.0
    streak.inputs["Roughness"].default_value = 0.65
    fine = nt.nodes.new("ShaderNodeTexNoise")
    fine.inputs["Scale"].default_value = 1.0
    fine.inputs["Detail"].default_value = 2.0
    fine_map = nt.nodes.new("ShaderNodeMapping")
    fine_map.inputs["Scale"].default_value = (5.0, 90.0, 1.0)

    bump = nt.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.4
    bump.inputs["Distance"].default_value = 0.01

    # Slight per-streak tone variation so the brass is not a flat colour.
    tone = nt.nodes.new("ShaderNodeMix")
    tone.data_type = "RGBA"
    tone.inputs["Factor"].default_value = 0.22
    tone.inputs["A"].default_value = tuple(min(c * brightness, 1.0) for c in BRASS[:3]) + (1.0,)
    tone.inputs["B"].default_value = (
        min(BRASS[0] * brightness * 0.7, 1.0),
        min(BRASS[1] * brightness * 0.7, 1.0),
        min(BRASS[2] * brightness * 0.7, 1.0),
        1.0,
    )

    tangent = nt.nodes.new("ShaderNodeTangent")
    tangent.direction_type = "UV_MAP"
    tangent.uv_map = "UVMap"

    bsdf.inputs["Metallic"].default_value = 1.0
    bsdf.inputs["Roughness"].default_value = roughness
    bsdf.inputs["Anisotropic"].default_value = 0.85
    bsdf.inputs["Anisotropic Rotation"].default_value = 0.0

    nt.links.new(texco.outputs["Object"], mapping.inputs["Vector"])
    nt.links.new(mapping.outputs["Vector"], streak.inputs["Vector"])
    nt.links.new(texco.outputs["Object"], fine_map.inputs["Vector"])
    nt.links.new(fine_map.outputs["Vector"], fine.inputs["Vector"])
    nt.links.new(streak.outputs["Fac"], bump.inputs["Height"])
    nt.links.new(streak.outputs["Fac"], tone.inputs["Factor"])
    nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
    nt.links.new(tone.outputs["Result"], bsdf.inputs["Base Color"])
    nt.links.new(tangent.outputs["Tangent"], bsdf.inputs["Tangent"])
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    # `fine` feeds a second, finer bump layer by blending into the height.
    blend = nt.nodes.new("ShaderNodeMath")
    blend.operation = "ADD"
    blend.inputs[1].default_value = 0.0
    nt.links.new(streak.outputs["Fac"], blend.inputs[0])
    nt.links.new(fine.outputs["Fac"], blend.inputs[1])
    nt.links.new(blend.outputs["Value"], bump.inputs["Height"])
    return mat


def build_plate(mat):
    # 100 px per Blender unit: a 7.68 x 1.5 plane is exactly the frame at z=0.
    bpy.ops.mesh.primitive_plane_add(size=1.0)
    plate = bpy.context.active_object
    plate.scale = (WIDTH / 100.0, HEIGHT / 100.0, 1.0)
    bpy.ops.object.transform_apply(scale=True)
    plate.data.uv_layers.new(name="UVMap")
    plate.data.materials.append(mat)
    return plate


def build_camera(scene):
    cam_data = bpy.data.cameras.new("cam")
    cam_data.lens = 50.0
    cam_data.sensor_fit = "HORIZONTAL"
    cam_data.sensor_width = 36.0
    # Frame width W at distance d: W = sensor * d / lens.
    dist = (WIDTH / 100.0) * cam_data.lens / cam_data.sensor_width
    cam = bpy.data.objects.new("cam", cam_data)
    cam.location = (0.0, 0.0, dist)
    scene.collection.objects.link(cam)
    scene.camera = cam
    return cam


def build_lights(scene, energy, key_x):
    key_data = bpy.data.lights.new("key", "AREA")
    key_data.shape = "RECTANGLE"
    key_data.size = 7.0
    key_data.size_y = 1.2
    key_data.energy = energy
    key = bpy.data.objects.new("key", key_data)
    key.location = (key_x, 0.2, 4.0)
    key.rotation_euler = (0.0, 0.0, 0.0)
    scene.collection.objects.link(key)

    fill_data = bpy.data.lights.new("fill", "AREA")
    fill_data.shape = "RECTANGLE"
    fill_data.size = 10.0
    fill_data.size_y = 3.0
    fill_data.energy = 30.0
    fill = bpy.data.objects.new("fill", fill_data)
    fill.location = (0.0, -1.0, 6.0)
    scene.collection.objects.link(fill)

    # Dim neutral world so the shadow side of the brushing never goes pure black.
    world = bpy.data.worlds.new("world")
    world.use_nodes = True
    bg = world.node_tree.nodes["Background"]
    bg.inputs["Color"].default_value = (0.16, 0.15, 0.14, 1.0)
    bg.inputs["Strength"].default_value = 0.25
    scene.world = world


def configure_render(scene, samples):
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = samples
    scene.cycles.seed = SEED
    scene.cycles.use_denoising = False
    scene.cycles.use_animated_seed = False
    scene.render.resolution_x = WIDTH
    scene.render.resolution_y = HEIGHT
    scene.render.resolution_percentage = 100
    scene.render.film_transparent = False
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGB"
    scene.render.image_settings.color_depth = "8"
    scene.render.image_settings.compression = 90
    scene.view_settings.view_transform = "Standard"
    scene.view_settings.look = "None"


def main():
    out_dir, samples = parse_args()
    out_dir.mkdir(parents=True, exist_ok=True)
    for name, (energy, key_x, brightness, roughness) in STATES.items():
        scene = reset_scene()
        configure_render(scene, samples)
        build_plate(build_material(brightness, roughness))
        build_camera(scene)
        build_lights(scene, energy, key_x)
        path = out_dir / f"{name}.png"
        scene.render.filepath = str(path.resolve())
        bpy.ops.render.render(write_still=True)
        print(f"RENDERED {path} {path.stat().st_size} bytes")


if __name__ == "__main__":
    main()
