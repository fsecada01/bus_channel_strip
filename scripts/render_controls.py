# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2025-2026 Francis Secada
"""Render the extra knob and fader styles with Blender (Phase 5, control diversity).

Usage (from the repo root):
    blender -b -P scripts/render_controls.py -- [--out assets/ui] [--samples 128] [--only knobs|faders|<asset names>]

Reuses the lathe, lighting and camera helpers from render_api550_assets.py, so every control
shares the same light (upper left) and the same top-down orthographic view.

Knobs (192x192 RGBA, same framing contract as the 550 kit: face is static, pointer rotates):
    knob_chicken      + knob_ptr_chicken   vintage pointer knob, the ivory head IS the pointer
    knob_fluted       (shared knob_pointer) scalloped aluminium skirt, black cap
    knob_davies       + knob_ptr_davies    big black knurled cylinder, numbered 0-10 scale
    knob_dual         + knob_ptr_dual      silver ring around a taller black inner knob, dot
    knob_hex          (shared knob_pointer) six-sided black grip, domed top

Faders (RGBA, 1 css px = 2 sprite px; travel along the long axis is track length minus 84):
    fader_track_tall 56x352   fader_track_short 56x208   fader_track_wide 352x56   fader_track_wshort 208x56
    fader_cap_{black,ivory,red}  56x84        fader_hcap_{black,ivory,red}  84x56
"""
import math
import sys
from pathlib import Path

import bmesh
import bpy
from mathutils import Vector

sys.path.insert(0, str(Path(__file__).resolve().parent))
import render_api550_assets as base  # noqa: E402

KNOB_PX = base.KNOB_PX
INK = (0.72, 0.72, 0.68)

KNOB_STYLES = ["knob_chicken", "knob_ptr_chicken", "knob_fluted", "knob_davies", "knob_ptr_davies", "knob_dual", "knob_ptr_dual", "knob_hex"]
TRACKS = {
    "fader_track_tall": (56, 352, False),
    "fader_track_short": (56, 208, False),
    "fader_track_wide": (352, 56, True),
    "fader_track_wshort": (208, 56, True),
}
CAPS = {
    "black": ((0.012, 0.012, 0.014), (0.85, 0.85, 0.80)),
    "ivory": ((0.62, 0.58, 0.46), (0.02, 0.02, 0.02)),
    "red": ((0.55, 0.04, 0.05), (0.90, 0.90, 0.86)),
}
CAP_W, CAP_H = 56, 84
TRAVEL_INSET = 0.42  # track units between the end of the track and the first/last tick


def mat(name, rgb, metallic=0.0, rough=0.4, **extra):
    m, nt, out = base.new_material(name)
    bsdf = base.principled(nt, rgb, metallic, rough, **extra)
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return m


def emissive(name, rgb, strength=1.0):
    m, nt, out = base.new_material(name)
    emit = nt.nodes.new("ShaderNodeEmission")
    emit.inputs["Color"].default_value = (*rgb, 1.0)
    emit.inputs["Strength"].default_value = strength
    nt.links.new(emit.outputs["Emission"], out.inputs["Surface"])
    return m


def soften(obj, width, segments=4):
    """Bevel hard edges and keep the big faces flat-shaded, like a moulded part."""
    bev = obj.modifiers.new("bevel", "BEVEL")
    bev.width = width
    bev.segments = segments
    bev.limit_method = "ANGLE"
    wn = obj.modifiers.new("wn", "WEIGHTED_NORMAL")
    wn.keep_sharp = True
    for poly in obj.data.polygons:
        poly.use_smooth = True


def modulate(obj, fn, r_min=0.0):
    """Scale each vertex radially by fn(angle); turns a lathe into a fluted or knurled part."""
    for v in obj.data.vertices:
        r = math.hypot(v.co.x, v.co.y)
        if r > r_min:
            k = fn(math.atan2(v.co.y, v.co.x))
            v.co.x *= k
            v.co.y *= k


def hull(points):
    """Convex hull (Andrew's monotone chain), counter-clockwise."""
    pts = sorted(set(points))
    if len(pts) < 3:
        return pts

    def cross(o, a, b):
        return (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])

    lower, upper = [], []
    for p in pts:
        while len(lower) >= 2 and cross(lower[-2], lower[-1], p) <= 0:
            lower.pop()
        lower.append(p)
    for p in reversed(pts):
        while len(upper) >= 2 and cross(upper[-2], upper[-1], p) <= 0:
            upper.pop()
        upper.append(p)
    return lower[:-1] + upper[:-1]


def prism(name, outline, z0, z1, top_scale, material):
    """Extrude a 2D outline between z0 and z1, shrinking the top ring by top_scale."""
    mesh = bpy.data.meshes.new(name)
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    bm = bmesh.new()
    bottom = [bm.verts.new((x, y, z0)) for x, y in outline]
    top = [bm.verts.new((x * top_scale, y * top_scale, z1)) for x, y in outline]
    n = len(outline)
    for i in range(n):
        j = (i + 1) % n
        bm.faces.new((bottom[i], bottom[j], top[j], top[i]))
    bm.faces.new(list(reversed(bottom)))
    bm.faces.new(top)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(mesh)
    bm.free()
    obj.data.materials.append(material)
    return obj


def tick_ring(ink_m, inner=1.16, count=base.TICKS):
    for i in range(count):
        t = i / (count - 1)
        ang = math.radians(-base.SWEEP_DEG + 2.0 * base.SWEEP_DEG * t)
        major = i in (0, count // 2, count - 1)
        r0, r1 = (inner, inner + 0.26) if major else (inner + 0.02, inner + 0.16)
        width = 0.06 if major else 0.04
        bpy.ops.mesh.primitive_cube_add()
        bar = bpy.context.active_object
        bar.scale = (width / 2.0, (r1 - r0) / 2.0, 0.003)
        rm = (r0 + r1) / 2.0
        bar.location = (math.sin(ang) * rm, math.cos(ang) * rm, -0.003)
        bar.rotation_euler = (0.0, 0.0, -ang)
        bar.data.materials.append(ink_m)


def numerals(ink_m, radius=1.58, size=0.38):
    """0..10 around the sweep, upright, like a printed dial scale."""
    for i in range(base.TICKS):
        t = i / (base.TICKS - 1)
        ang = math.radians(-base.SWEEP_DEG + 2.0 * base.SWEEP_DEG * t)
        curve = bpy.data.curves.new(f"num{i}", "FONT")
        curve.body = str(i)
        curve.size = size
        curve.align_x = "CENTER"
        curve.align_y = "CENTER"
        curve.extrude = 0.004
        obj = bpy.data.objects.new(f"num{i}", curve)
        bpy.context.scene.collection.objects.link(obj)
        obj.location = (math.sin(ang) * radius, math.cos(ang) * radius, -0.002)
        obj.data.materials.append(ink_m)


# ── Knob styles ────────────────────────────────────────────────────────────────────────


def build_chicken_face(scene):
    skirt_m, cap_m, ink_m = base.knob_materials((0.5, 0.5, 0.5))
    base.lathe("collar", [(0.0, 0.0), (0.90, 0.0), (0.94, 0.04), (0.94, 0.16), (0.86, 0.22), (0.0, 0.22)], skirt_m)
    tick_ring(ink_m, inner=1.16)


def build_chicken_pointer(scene):
    head_m = mat("head", (0.80, 0.77, 0.66), 0.0, 0.38, Specular_IOR_Level=0.6)
    pts = [(0.62 * math.cos(a * math.tau / 72), 0.62 * math.sin(a * math.tau / 72)) for a in range(72)]
    pts += [(0.07 * math.cos(a * math.tau / 16), 1.10 + 0.07 * math.sin(a * math.tau / 16)) for a in range(16)]
    head = prism("head", hull(pts), 0.20, 0.46, 0.86, head_m)
    soften(head, 0.05)
    # A black dot at the pivot, the classic chicken-head screw.
    dot_m = mat("dot", (0.02, 0.02, 0.02), 0.0, 0.5)
    bpy.ops.mesh.primitive_cylinder_add(radius=0.11, depth=0.01, location=(0.0, 0.0, 0.455))
    bpy.context.active_object.data.materials.append(dot_m)


def build_fluted_face(scene):
    skirt_m, cap_m, ink_m = base.knob_materials((0.74, 0.75, 0.77))
    skirt = [(0.0, 0.0), (0.96, 0.0), (1.0, 0.04), (1.0, 0.34), (0.94, 0.42), (0.80, 0.45), (0.0, 0.45)]
    body = base.lathe("fluted", skirt, cap_m, segments=288)
    flutes = 18
    modulate(body, lambda th: 1.0 - 0.055 * (0.5 - 0.5 * math.cos(flutes * th)), r_min=0.5)
    cap = [(0.0, 0.47), (0.58, 0.47), (0.62, 0.48), (0.64, 0.51), (0.60, 0.54), (0.0, 0.55)]
    base.lathe("fcap", cap, skirt_m)
    tick_ring(ink_m, inner=1.16)


def build_davies_face(scene):
    skirt_m, cap_m, ink_m = base.knob_materials((0.78, 0.79, 0.80))
    body = base.lathe(
        "davies",
        [(0.0, 0.0), (0.92, 0.0), (0.96, 0.03), (0.96, 0.46), (0.90, 0.54), (0.0, 0.54)],
        skirt_m,
        segments=432,
    )
    # Knurled edge: sharp-ish teeth around the rim.
    modulate(body, lambda th: 1.0 - 0.03 * (0.5 - 0.5 * math.copysign(abs(math.cos(30 * th)) ** 0.5, 1.0)), r_min=0.5)
    base.lathe("dcap", [(0.0, 0.55), (0.30, 0.55), (0.34, 0.555), (0.34, 0.565), (0.0, 0.57)], cap_m)
    tick_ring(ink_m, inner=1.14)
    numerals(ink_m)


def build_davies_pointer(scene):
    line = emissive("dline", (0.96, 0.96, 0.92))
    bpy.ops.mesh.primitive_cube_add()
    bar = bpy.context.active_object
    bar.scale = (0.04, 0.27, 0.006)
    bar.location = (0.0, 0.63, 0.545)
    bar.data.materials.append(line)


def build_dual_face(scene):
    skirt_m, cap_m, ink_m = base.knob_materials((0.74, 0.75, 0.77))
    base.lathe("ring", [(0.0, 0.0), (0.96, 0.0), (1.0, 0.04), (1.0, 0.18), (0.94, 0.26), (0.0, 0.28)], cap_m)
    base.lathe("inner", [(0.0, 0.28), (0.60, 0.28), (0.60, 0.58), (0.54, 0.66), (0.0, 0.68)], skirt_m)
    tick_ring(ink_m, inner=1.16)


def build_dual_pointer(scene):
    dot = emissive("dot", (0.96, 0.96, 0.92))
    bpy.ops.mesh.primitive_cylinder_add(radius=0.07, depth=0.012, location=(0.0, 0.36, 0.686))
    bpy.context.active_object.data.materials.append(dot)


def build_hex_face(scene):
    skirt_m, cap_m, ink_m = base.knob_materials((0.62, 0.62, 0.64))
    body = base.lathe(
        "hex",
        [(0.0, 0.0), (0.98, 0.0), (1.0, 0.04), (1.0, 0.30), (0.94, 0.40), (0.80, 0.44), (0.0, 0.44)],
        skirt_m,
        segments=360,
    )
    apothem = math.cos(math.radians(30))
    modulate(body, lambda th: apothem / math.cos(((th + math.radians(30)) % math.radians(60)) - math.radians(30)))
    base.lathe("hcap", [(0.0, 0.46), (0.52, 0.46), (0.56, 0.47), (0.56, 0.50), (0.0, 0.52)], cap_m)
    tick_ring(ink_m, inner=1.16)


KNOB_BUILDERS = {
    "knob_chicken": (build_chicken_face, 3.4, True),
    "knob_ptr_chicken": (build_chicken_pointer, 3.4, False),
    "knob_fluted": (build_fluted_face, 3.4, True),
    "knob_davies": (build_davies_face, 3.9, True),
    "knob_ptr_davies": (build_davies_pointer, 3.9, False),
    "knob_dual": (build_dual_face, 3.4, True),
    "knob_ptr_dual": (build_dual_pointer, 3.4, False),
    "knob_hex": (build_hex_face, 3.4, True),
}


def render_knob_style(name, out_dir, samples):
    builder, scale, is_face = KNOB_BUILDERS[name]
    scene = base.reset_scene()
    base.configure_render(scene, samples, KNOB_PX, KNOB_PX, True)
    builder(scene)
    if is_face:
        base.build_shadow_catcher()
    base.build_camera(scene, scale)
    base.studio_light(scene)
    if not is_face:
        # Pointer sprites overlay the face, so they must not carry a floor of their own.
        world = scene.world
        world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.5
    base.render_to(scene, out_dir / f"{name}.png")


# ── Faders ─────────────────────────────────────────────────────────────────────────────


def render_track(name, w, h, horizontal, out_dir, samples):
    scene = base.reset_scene()
    base.configure_render(scene, samples, w, h, True)
    alu_m = mat("alu", (0.72, 0.73, 0.75), 0.9, 0.34)
    slot_m = mat("slot", (0.005, 0.005, 0.006), 0.0, 0.6)
    ink_m = mat("ink", INK, 0.0, 0.7)
    length = (h if not horizontal else w) / 100.0
    if horizontal:
        length = w / 100.0
    # Build vertically, then turn the camera for the horizontal variants.
    bpy.ops.mesh.primitive_cube_add()
    bezel = bpy.context.active_object
    bezel.scale = (0.13, length / 2.0 - 0.06, 0.015)
    bezel.location = (0.0, 0.0, 0.015)
    bezel.data.materials.append(alu_m)
    soften(bezel, 0.012, 3)
    bpy.ops.mesh.primitive_cube_add()
    slot = bpy.context.active_object
    slot.scale = (0.032, length / 2.0 - 0.16, 0.004)
    slot.location = (0.0, 0.0, 0.031)
    slot.data.materials.append(slot_m)
    ticks = 11
    span = length - 2.0 * TRAVEL_INSET
    for i in range(ticks):
        y = -span / 2.0 + span * i / (ticks - 1)
        major = i in (0, ticks // 2, ticks - 1)
        for side in (-1.0, 1.0):
            x0, x1 = (0.19, 0.27) if major else (0.19, 0.235)
            bpy.ops.mesh.primitive_cube_add()
            tick = bpy.context.active_object
            tick.scale = ((x1 - x0) / 2.0, 0.012 if major else 0.008, 0.003)
            tick.location = (side * (x0 + x1) / 2.0, y, 0.0)
            tick.data.materials.append(ink_m)
    base.build_shadow_catcher()
    base.build_camera(scene, length)
    if horizontal:
        scene.camera.rotation_euler = (0.0, 0.0, math.radians(-90.0))
    base.studio_light(scene)
    base.render_to(scene, out_dir / f"{name}.png")


def render_cap(colour, horizontal, out_dir, samples):
    body_rgb, line_rgb = CAPS[colour]
    name = f"fader_{'hcap' if horizontal else 'cap'}_{colour}"
    w, h = (CAP_H, CAP_W) if horizontal else (CAP_W, CAP_H)
    scene = base.reset_scene()
    base.configure_render(scene, samples, w, h, True)
    body_m = mat("cap", body_rgb, 0.0, 0.30, Specular_IOR_Level=0.8)
    # Fine grip ridges across the travel direction.
    nt = body_m.node_tree
    texco = nt.nodes.new("ShaderNodeTexCoord")
    wave = nt.nodes.new("ShaderNodeTexWave")
    wave.wave_type = "BANDS"
    wave.bands_direction = "Y"
    wave.inputs["Scale"].default_value = 30.0
    wave.inputs["Distortion"].default_value = 0.0
    bump = nt.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.5
    bump.inputs["Distance"].default_value = 0.01
    nt.links.new(texco.outputs["Object"], wave.inputs["Vector"])
    nt.links.new(wave.outputs["Fac"], bump.inputs["Height"])
    bsdf = next(n for n in nt.nodes if n.type == "BSDF_PRINCIPLED")
    nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
    line_m = mat("capline", line_rgb, 0.0, 0.55)
    bpy.ops.mesh.primitive_cube_add()
    body = bpy.context.active_object
    body.scale = (0.23, 0.36, 0.08)
    body.location = (0.0, 0.0, 0.08)
    body.data.materials.append(body_m)
    soften(body, 0.045, 5)
    bpy.ops.mesh.primitive_cube_add()
    line = bpy.context.active_object
    line.scale = (0.20, 0.012, 0.002)
    line.location = (0.0, 0.0, 0.1615)
    line.data.materials.append(line_m)
    base.build_shadow_catcher()
    base.build_camera(scene, CAP_H / 100.0)
    if horizontal:
        scene.camera.rotation_euler = (0.0, 0.0, math.radians(-90.0))
    base.studio_light(scene)
    base.render_to(scene, out_dir / f"{name}.png")


def main():
    out_dir, samples, only = base.parse_args()
    out_dir.mkdir(parents=True, exist_ok=True)
    wanted = set(only.split(",")) if only else None

    def want(category, name):
        return wanted is None or category in wanted or name in wanted

    for name in KNOB_STYLES:
        if want("knobs", name):
            render_knob_style(name, out_dir, samples)
    for name, (w, h, horizontal) in TRACKS.items():
        if want("faders", name):
            render_track(name, w, h, horizontal, out_dir, samples)
    for colour in CAPS:
        for horizontal in (False, True):
            name = f"fader_{'hcap' if horizontal else 'cap'}_{colour}"
            if want("faders", name):
                render_cap(colour, horizontal, out_dir, samples)


if __name__ == "__main__":
    main()
