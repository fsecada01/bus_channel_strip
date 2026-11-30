"""Render the API 550 hardware kit with Blender (Phase 5).

Usage (from the repo root):
    blender -b -P scripts/render_api550_assets.py -- [--out assets/ui] [--samples 128] [--only knobs|faceplate|pointer|buttons|<asset names>]

Outputs (all deterministic: Cycles CPU, fixed seed, no denoiser):
    knob_api_gain.png    192x192 RGBA  black skirt, orange anodized cap
    knob_api_freq.png    192x192 RGBA  black skirt, blue anodized cap
    knob_api_q.png       192x192 RGBA  black skirt, steel-grey cap
    knob_pointer.png     192x192 RGBA  white indicator line, rotated at runtime by vizia
    api550_faceplate.png 512x1024 RGB  dark anodized brushed panel

The knob sprites are rotationally symmetric (light from the upper left stays fixed, which is
what a real knob does when turned), so the runtime only rotates the pointer sprite. They
include the printed tick ring and a baked soft drop shadow on a transparent background.
Keep the sizes in sync with expected_size() in src/ui_assets.rs tests.
"""
import math
import sys
from pathlib import Path

import bmesh
import bpy
from mathutils import Vector

SEED = 20261129
KNOB_PX = 192
FACE_W, FACE_H = 512, 1024

# name -> cap colour (linear RGB)
KNOBS = {
    "knob_api_gain": (0.80, 0.30, 0.06),
    "knob_api_freq": (0.08, 0.34, 0.62),
    "knob_api_q": (0.48, 0.50, 0.53),
    # One cap colour per remaining module; the label colours already tell them apart on screen.
    "knob_brass": (0.62, 0.42, 0.08),  # Pultec
    "knob_oxide": (0.42, 0.15, 0.06),  # Transformer
    "knob_crimson": (0.62, 0.05, 0.09),  # Punch
    "knob_indigo": (0.20, 0.26, 0.60),  # Haas
    "knob_chrome": (0.74, 0.75, 0.77),  # ButterComp2 in 1176 FET mode
    "knob_bakelite": (0.018, 0.018, 0.020),  # ButterComp2 in LA-2A (optical) mode
    "knob_slate": (0.20, 0.27, 0.34),  # ButterComp2 in VCA mode
    "knob_teal": (0.10, 0.36, 0.30),  # Dynamic EQ
}

# name -> lit. Push buttons for the FET ratio row (and its auto-release switch).
BUTTONS = {"ratio_btn_off": False, "ratio_btn_on": True}
BTN_W, BTN_H = 128, 80

# name -> faceplate finish: base colour (linear), metallic, roughness, anisotropy,
# brush scale (x, y) and bump strength. Dark so lettering and knobs read; the hue is the
# module's accent from styles.rs.
FACEPLATES = {
    "api550_faceplate": ((0.095, 0.115, 0.135), 0.9, 0.42, 0.7, (1.2, 40.0), 0.5),
    "buttercomp2_faceplate": ((0.115, 0.070, 0.036), 0.9, 0.45, 0.7, (1.2, 36.0), 0.5),
    "pultec_faceplate": ((0.150, 0.125, 0.050), 0.9, 0.50, 0.6, (1.0, 28.0), 0.55),
    "transformer_faceplate": ((0.110, 0.052, 0.030), 0.8, 0.58, 0.3, (3.0, 14.0), 0.8),
    "punch_faceplate": ((0.140, 0.034, 0.044), 0.9, 0.40, 0.7, (1.2, 44.0), 0.5),
    # 1176 look: near-black crinkle paint, no brushing.
    "fet_faceplate": ((0.012, 0.012, 0.014), 0.0, 0.38, 0.0, (34.0, 34.0), 1.0, 0.35),
    # LA-2A look: light brushed silver-grey panel.
    "optical_faceplate": ((0.95, 0.93, 0.86), 0.2, 0.48, 0.5, (1.2, 40.0), 0.4),
    # VCA look: graphite panel, fine vertical brushing.
    "vca_faceplate": ((0.052, 0.056, 0.062), 0.9, 0.42, 0.8, (1.0, 46.0), 0.5),
    # Dynamic EQ: dark teal-graphite brushed plate (card face and, wider, the back view).
    "dyneq_faceplate": ((0.030, 0.058, 0.052), 0.9, 0.42, 0.7, (1.2, 40.0), 0.5),
    "haas_faceplate": ((0.050, 0.060, 0.125), 0.9, 0.42, 0.7, (1.2, 40.0), 0.5),
}

# name -> (finish, width, height). Wide plates for the full-width back views (stretched to fit).
BACKPLATES = {
    "dyneq_backplate": ((0.030, 0.058, 0.052), 0.9, 0.42, 0.7, (1.2, 40.0), 0.5, 768, 480),
    "sheen_backplate": ((0.085, 0.052, 0.022), 0.9, 0.45, 0.7, (1.2, 40.0), 0.5, 768, 480),
}

# Tick ring: the sweep matches the runtime pointer (-135 deg .. +135 deg from straight up).
SWEEP_DEG = 135.0
TICKS = 11


def parse_args():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    out, samples, only = Path("assets/ui"), 128, None
    i = 0
    while i < len(argv):
        if argv[i] == "--out":
            out = Path(argv[i + 1])
        elif argv[i] == "--samples":
            samples = int(argv[i + 1])
        elif argv[i] == "--only":
            only = argv[i + 1]
        else:
            raise SystemExit(f"unknown argument {argv[i]}")
        i += 2
    return out, samples, only


def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    return bpy.context.scene


def configure_render(scene, samples, w, h, transparent):
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = samples
    scene.cycles.seed = SEED
    scene.cycles.use_denoising = False
    scene.cycles.use_animated_seed = False
    scene.cycles.film_exposure = 1.0
    scene.render.resolution_x = w
    scene.render.resolution_y = h
    scene.render.resolution_percentage = 100
    scene.render.film_transparent = transparent
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGBA" if transparent else "RGB"
    scene.render.image_settings.color_depth = "8"
    scene.render.image_settings.compression = 90
    scene.view_settings.view_transform = "Standard"
    scene.view_settings.look = "None"


def principled(nt, base, metallic, roughness, **extra):
    bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
    bsdf.inputs["Base Color"].default_value = (*base, 1.0)
    bsdf.inputs["Metallic"].default_value = metallic
    bsdf.inputs["Roughness"].default_value = roughness
    for key, val in extra.items():
        bsdf.inputs[key.replace("_", " ")].default_value = val
    return bsdf


def new_material(name):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    mat.node_tree.nodes.clear()
    out = mat.node_tree.nodes.new("ShaderNodeOutputMaterial")
    return mat, mat.node_tree, out


def lathe(name, profile, mat, segments=96):
    """Revolve a (radius, z) profile around the Z axis into a smooth-shaded mesh."""
    mesh = bpy.data.meshes.new(name)
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    bm = bmesh.new()
    verts = [bm.verts.new((r, 0.0, z)) for r, z in profile]
    for a, b in zip(verts, verts[1:]):
        bm.edges.new((a, b))
    bmesh.ops.spin(
        bm,
        geom=list(bm.verts) + list(bm.edges),
        cent=(0, 0, 0),
        axis=(0, 0, 1),
        angle=math.tau,
        steps=segments,
        use_merge=True,
    )
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(mesh)
    bm.free()
    for poly in mesh.polygons:
        poly.use_smooth = True
    obj.data.materials.append(mat)
    return obj


def knob_materials(cap_rgb):
    # Skirt: black, slightly rubbery, with fine radial grip ridges on the bevel.
    skirt, nt, out = new_material("skirt")
    texco = nt.nodes.new("ShaderNodeTexCoord")
    grad = nt.nodes.new("ShaderNodeTexGradient")
    grad.gradient_type = "RADIAL"
    mult = nt.nodes.new("ShaderNodeMath")
    mult.operation = "MULTIPLY"
    mult.inputs[1].default_value = 90.0 * math.tau
    sine = nt.nodes.new("ShaderNodeMath")
    sine.operation = "SINE"
    bump = nt.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.35
    bump.inputs["Distance"].default_value = 0.01
    bsdf = principled(nt, (0.018, 0.018, 0.02), 0.0, 0.45, Specular_IOR_Level=0.6)
    nt.links.new(texco.outputs["Object"], grad.inputs["Vector"])
    nt.links.new(grad.outputs["Fac"], mult.inputs[0])
    nt.links.new(mult.outputs["Value"], sine.inputs[0])
    nt.links.new(sine.outputs["Value"], bump.inputs["Height"])
    nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])

    # Cap: anodized aluminium, fine radial brushing (spun-metal look).
    cap, nt, out = new_material("cap")
    texco = nt.nodes.new("ShaderNodeTexCoord")
    mapping = nt.nodes.new("ShaderNodeMapping")
    mapping.inputs["Scale"].default_value = (1.0, 1.0, 1.0)
    # Concentric rings read as machined/spun metal when seen from above.
    wave = nt.nodes.new("ShaderNodeTexWave")
    wave.wave_type = "RINGS"
    wave.rings_direction = "Z"
    wave.inputs["Scale"].default_value = 60.0
    wave.inputs["Distortion"].default_value = 2.0
    wave.inputs["Detail"].default_value = 3.0
    bump = nt.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = 0.08
    bump.inputs["Distance"].default_value = 0.005
    bsdf = principled(nt, cap_rgb, 0.85, 0.32)
    nt.links.new(texco.outputs["Object"], wave.inputs["Vector"])
    nt.links.new(wave.outputs["Fac"], bump.inputs["Height"])
    nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])

    # Printed marks: matte off-white.
    ink, nt, out = new_material("ink")
    bsdf = principled(nt, (0.72, 0.72, 0.68), 0.0, 0.7)
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return skirt, cap, ink


def build_knob(scene, cap_rgb):
    skirt_m, cap_m, ink_m = knob_materials(cap_rgb)
    # (radius, height) profiles, units: 1.0 = skirt radius. Skirt: wide chamfered base.
    skirt = [(0.0, 0.0), (0.96, 0.0), (1.0, 0.04), (1.0, 0.30), (0.93, 0.40), (0.84, 0.43), (0.0, 0.43)]
    lathe("skirt", skirt, skirt_m)
    # Cap: dished anodized disc inset in the skirt.
    cap = [(0.0, 0.452), (0.62, 0.452), (0.66, 0.46), (0.68, 0.485), (0.64, 0.53), (0.0, 0.54)]
    lathe("cap", cap, cap_m)

    # Tick ring on the panel: small flat bars outside the skirt, swept like the pointer.
    for i in range(TICKS):
        t = i / (TICKS - 1)
        ang = math.radians(-SWEEP_DEG + 2.0 * SWEEP_DEG * t)
        major = i in (0, TICKS // 2, TICKS - 1)
        r0, r1 = (1.16, 1.42) if major else (1.18, 1.32)
        width = 0.06 if major else 0.04
        bpy.ops.mesh.primitive_cube_add()
        bar = bpy.context.active_object
        bar.scale = (width / 2.0, (r1 - r0) / 2.0, 0.003)
        rm = (r0 + r1) / 2.0
        # Angle 0 points straight up (+Y); positive angle sweeps clockwise on screen (+X).
        bar.location = (math.sin(ang) * rm, math.cos(ang) * rm, -0.003)
        bar.rotation_euler = (0.0, 0.0, -ang)
        bar.data.materials.append(ink_m)


def build_shadow_catcher():
    mat, nt, out = new_material("catcher")
    bsdf = principled(nt, (0.5, 0.5, 0.5), 0.0, 1.0)
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    bpy.ops.mesh.primitive_plane_add(size=8.0, location=(0, 0, -0.004))
    plane = bpy.context.active_object
    plane.is_shadow_catcher = True
    plane.data.materials.append(mat)


def build_camera(scene, ortho_scale):
    cam_data = bpy.data.cameras.new("cam")
    cam_data.type = "ORTHO"
    cam_data.ortho_scale = ortho_scale
    cam = bpy.data.objects.new("cam", cam_data)
    cam.location = (0.0, 0.0, 6.0)
    scene.collection.objects.link(cam)
    scene.camera = cam


def render_to(scene, path):
    scene.render.filepath = str(path.resolve())
    bpy.ops.render.render(write_still=True)
    print(f"RENDERED {path} {path.stat().st_size} bytes")


def studio_light(scene):
    # Key light from the upper left, soft; the shadow falls to the lower right.
    key = bpy.data.lights.new("key", "AREA")
    key.shape = "DISK"
    key.size = 3.0
    key.energy = 420.0
    key_obj = bpy.data.objects.new("key", key)
    key_obj.location = (-2.6, 2.6, 4.0)
    key_obj.rotation_euler = (math.radians(-32), math.radians(-32), 0.0)
    # Point the light at the origin.
    direction = Vector((0, 0, 0)) - key_obj.location
    key_obj.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(key_obj)
    world = bpy.data.worlds.new("world")
    world.use_nodes = True
    bg = world.node_tree.nodes["Background"]
    bg.inputs["Color"].default_value = (0.55, 0.57, 0.6, 1.0)
    bg.inputs["Strength"].default_value = 0.5
    scene.world = world


def render_knob(name, cap_rgb, out_dir, samples):
    scene = reset_scene()
    configure_render(scene, samples, KNOB_PX, KNOB_PX, True)
    build_knob(scene, cap_rgb)
    build_shadow_catcher()
    # 3.6 units across: skirt radius 1 + tick ring to 1.42 + shadow margin.
    build_camera(scene, 3.4)

    studio_light(scene)
    render_to(scene, out_dir / f"{name}.png")


def render_button(name, lit, out_dir, samples):
    """Black glossy push button in a thin steel bezel; the lit one sits lower with an amber edge."""
    scene = reset_scene()
    configure_render(scene, samples, BTN_W, BTN_H, True)
    body_m, nt, out = new_material("btn")
    bsdf = principled(nt, (0.02, 0.02, 0.022), 0.0, 0.28, Specular_IOR_Level=0.7)
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    bezel_m, nt, out = new_material("bezel")
    bsdf = principled(nt, (0.62, 0.63, 0.66), 0.9, 0.3)
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])

    bpy.ops.mesh.primitive_cube_add()
    bezel = bpy.context.active_object
    bezel.scale = (0.86, 0.47, 0.03)
    bezel.location = (0.0, 0.0, 0.03)
    bezel.data.materials.append(bezel_m)

    bpy.ops.mesh.primitive_cube_add()
    body = bpy.context.active_object
    drop = 0.05 if lit else 0.0
    body.scale = (0.76, 0.38, 0.10)
    body.location = (0.0, 0.0, 0.11 - drop)
    mod = body.modifiers.new("bevel", "BEVEL")
    mod.width = 0.07
    mod.segments = 4
    body.data.materials.append(body_m)
    for poly in body.data.polygons:
        poly.use_smooth = True

    if lit:
        glow_m, nt, out = new_material("glow")
        emit = nt.nodes.new("ShaderNodeEmission")
        emit.inputs["Color"].default_value = (1.0, 0.42, 0.04, 1.0)
        emit.inputs["Strength"].default_value = 5.0
        nt.links.new(emit.outputs["Emission"], out.inputs["Surface"])
        bpy.ops.mesh.primitive_cube_add()
        strip = bpy.context.active_object
        strip.scale = (0.55, 0.018, 0.004)
        strip.location = (0.0, -0.27, 0.215 - drop)
        strip.data.materials.append(glow_m)

    build_shadow_catcher()
    build_camera(scene, 2.0)
    studio_light(scene)
    render_to(scene, out_dir / f"{name}.png")


def render_pointer(out_dir, samples):
    scene = reset_scene()
    configure_render(scene, samples, KNOB_PX, KNOB_PX, True)
    mat, nt, out = new_material("pointer")
    emit = nt.nodes.new("ShaderNodeEmission")
    emit.inputs["Color"].default_value = (0.96, 0.96, 0.92, 1.0)
    emit.inputs["Strength"].default_value = 1.0
    nt.links.new(emit.outputs["Emission"], out.inputs["Surface"])
    # A thin line from the cap edge toward the rim, straight up (+Y), in knob units.
    bpy.ops.mesh.primitive_cube_add()
    bar = bpy.context.active_object
    bar.scale = (0.045, 0.30, 0.01)
    bar.location = (0.0, 0.34, 0.56)
    bar.data.materials.append(mat)
    # Same camera framing as the knob so the pointer lines up pixel for pixel.
    build_camera(scene, 3.4)
    world = bpy.data.worlds.new("world")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.0
    scene.world = world
    render_to(scene, out_dir / "knob_pointer.png")


def render_faceplate(name, finish, out_dir, samples, w=None, h=None):
    w = w or FACE_W
    h = h or FACE_H
    base, metallic, roughness, aniso, (bx, by), bump_strength, *extra = finish
    bump_distance = extra[0] if extra else 0.01
    scene = reset_scene()
    configure_render(scene, samples, w, h, False)
    mat, nt, out = new_material("panel")
    texco = nt.nodes.new("ShaderNodeTexCoord")
    mapping = nt.nodes.new("ShaderNodeMapping")
    # Horizontal brushing, as on the brass plate but much finer and darker.
    mapping.inputs["Scale"].default_value = (bx, by, 1.0)
    streak = nt.nodes.new("ShaderNodeTexNoise")
    streak.inputs["Scale"].default_value = 1.0
    streak.inputs["Detail"].default_value = 6.0
    bump = nt.nodes.new("ShaderNodeBump")
    bump.inputs["Strength"].default_value = bump_strength
    bump.inputs["Distance"].default_value = bump_distance
    bsdf = principled(nt, base, metallic, roughness, Anisotropic=aniso)
    tangent = nt.nodes.new("ShaderNodeTangent")
    tangent.direction_type = "UV_MAP"
    tangent.uv_map = "UVMap"
    nt.links.new(texco.outputs["Object"], mapping.inputs["Vector"])
    nt.links.new(mapping.outputs["Vector"], streak.inputs["Vector"])
    nt.links.new(streak.outputs["Fac"], bump.inputs["Height"])
    nt.links.new(bump.outputs["Normal"], bsdf.inputs["Normal"])
    nt.links.new(tangent.outputs["Tangent"], bsdf.inputs["Tangent"])
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])

    bpy.ops.mesh.primitive_plane_add(size=1.0)
    plate = bpy.context.active_object
    plate.scale = (w / 100.0, h / 100.0, 1.0)
    bpy.ops.object.transform_apply(scale=True)
    plate.data.uv_layers.new(name="UVMap")
    plate.data.materials.append(mat)

    cam_data = bpy.data.cameras.new("cam")
    cam_data.lens = 50.0
    cam_data.sensor_fit = "HORIZONTAL"
    cam_data.sensor_width = 36.0
    dist = (w / 100.0) * cam_data.lens / cam_data.sensor_width
    cam = bpy.data.objects.new("cam", cam_data)
    cam.location = (0.0, 0.0, dist)
    scene.collection.objects.link(cam)
    scene.camera = cam

    key = bpy.data.lights.new("key", "AREA")
    key.shape = "RECTANGLE"
    key.size = 40.0
    key.size_y = 40.0
    key.energy = 1900.0
    key_obj = bpy.data.objects.new("key", key)
    key_obj.location = (-1.0, 1.5, 8.0)
    scene.collection.objects.link(key_obj)
    world = bpy.data.worlds.new("world")
    world.use_nodes = True
    bg = world.node_tree.nodes["Background"]
    bg.inputs["Color"].default_value = (0.2, 0.22, 0.25, 1.0)
    bg.inputs["Strength"].default_value = 0.35
    scene.world = world
    render_to(scene, out_dir / f"{name}.png")


def main():
    out_dir, samples, only = parse_args()
    out_dir.mkdir(parents=True, exist_ok=True)
    # --only takes a category (knobs, pointer, faceplate) or exact asset names, comma separated.
    wanted = set(only.split(",")) if only else None

    def want(category, name=None):
        return wanted is None or category in wanted or (name in wanted if name else False)

    for name, rgb in KNOBS.items():
        if want("knobs", name):
            render_knob(name, rgb, out_dir, samples)
    if want("pointer", "knob_pointer"):
        render_pointer(out_dir, samples)
    for name, lit in BUTTONS.items():
        if want("buttons", name):
            render_button(name, lit, out_dir, samples)
    for name, finish in FACEPLATES.items():
        if want("faceplate", name):
            render_faceplate(name, finish, out_dir, samples)
    for name, (*finish, bw, bh) in BACKPLATES.items():
        if want("backplate", name):
            render_faceplate(name, tuple(finish), out_dir, samples, bw, bh)


if __name__ == "__main__":
    main()
