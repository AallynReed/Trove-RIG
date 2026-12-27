"""Imports files, exports them again, and compares where every corner is. The add-on has to be installed.

blender --background --python-exit-code 1 --python blender/test.py -- FOLDER_FOR_RESULTS FILE...
A second file after a + is an animation for the first: model.gr2+run.gr2
"""

import sys
from pathlib import Path

import bpy
import numpy as np
from mathutils import Vector

ADDON = "bl_ext.user_default.trove_rig"
load, maths, save, tool = (__import__(f"{ADDON}.{name}", fromlist=["x"]) for name in ("load", "maths", "save", "tool"))
FRAMES = 5


def sort(scene, mesh):
    return np.argsort(scene.numbers(mesh["triangle_materials"], "<i4"), kind="stable")


def corners(scenes, part, by_material=False):
    """The corners of each mesh by its name, at a part of the animation, and their size."""
    root, animated = scenes[0].root, scenes[-1]
    found = {}
    for model in root["models"]:
        if model["skeleton"] is None:
            continue
        bones = root["skeletons"][model["skeleton"]]["bones"]
        tracks = {}
        for animation in animated.root["animations"][:1]:
            groups = [group for group in animation["groups"] if not group["morphs"]]
            own = [group for group in groups if group["name"].lower() == model["name"].lower()]
            for group in own or (groups if len(root["models"]) == len(groups) == 1 else []):
                at = round(part * (animation["samples"] - 1))
                for track in group["tracks"]:
                    all = [
                        animated.numbers(track[name], "<f4", width)[at]
                        for name, width in (("positions", 3), ("orientations", 4), ("scale_shears", 9))
                    ]
                    tracks[track["name"]] = maths.matrices(*all)
        worlds = []
        for bone in bones:
            local = tracks.get(bone["name"], maths.matrix(bone))
            worlds.append(local if bone["parent"] is None else worlds[bone["parent"]] @ local)
        moves = {
            bone["name"].lower(): world @ np.array(bone["inverse"]).reshape(4, 4).T
            for bone, world in reversed(list(zip(bones, worlds)))
        }
        for place in model["meshes"]:
            mesh = root["meshes"][place]
            if not mesh:
                continue
            points = scenes[0].numbers(mesh["positions"], "<f4", 3)
            groups = [group for animation in animated.root["animations"][:1] for group in animation["groups"]]
            for group in groups:
                shared = group["name"] == load.CURVES
                if not shared and not (group["morphs"] and group["name"].lower() == mesh["name"].lower()):
                    continue
                whole = 100 if shared and animated.root["source"].lower().endswith(".max") else 1
                at = round(part * (animated.root["animations"][0]["samples"] - 1))
                still = points
                for shape in mesh["shapes"]:
                    for vector in group["vectors"]:
                        if vector["name"] == shape["name"]:
                            much = animated.numbers(vector["values"], "<f4")[at] / whole
                            moved = scenes[0].numbers(shape["positions"], "<f4", 3)
                            points = points + much * (moved - still)
            width = mesh["bones_per_point"]
            own = scenes[0].numbers(mesh["point_bones"], "<i4", width)
            weights = scenes[0].numbers(mesh["point_weights"], "<f4", width)
            all = np.array([moves[name.lower()] for name in mesh["bones"]])
            both = np.einsum("pb,pbij->pij", weights, all[own])
            points = np.einsum("pij,pj->pi", both, np.c_[points, np.ones(len(points))])[:, :3]
            order = scenes[0].numbers(mesh["corners"], "<i4")
            if by_material:
                order = order.reshape(-1, 3)[sort(scenes[0], mesh)].ravel()
            placed = maths.matrix(model["placement"])
            found.setdefault(mesh["name"], []).append(points[order] @ placed[:3, :3].T + placed[:3, 3])
    return found


def in_blender(part):
    scene = bpy.context.scene
    at = scene.frame_start + round(part * (scene.frame_end - scene.frame_start))
    scene.frame_set(at)
    graph = bpy.context.evaluated_depsgraph_get()
    found = {}
    for thing in scene.objects:
        if thing.type != "MESH":
            continue
        made = thing.evaluated_get(graph)
        mesh = made.to_mesh()
        points = save.read(mesh.vertices, "co", 3)[save.read(mesh.loops, "vertex_index", 1, "<i4")]
        world = load.array(made.matrix_world)
        found.setdefault(thing.get("granny_name", thing.name), []).append(points @ world[:3, :3].T + world[:3, 3])
        made.to_mesh_clear()
    return found


def away(ours, theirs, size):
    """The largest difference as a part of the size of everything."""
    worst = 0, ""
    for name in theirs:
        for b in theirs[name]:
            # Several can have the same name.
            fitting = [np.abs(a - b).max(initial=0) for a in ours[name] if a.shape == b.shape]
            assert fitting, f"{name} has other corners"
            worst = max(worst, (min(fitting) / size, name))
    return worst


def layers(scene):
    """Normals, texture coordinates and shapes for each corner."""
    for mesh in filter(None, scene.root["meshes"]):
        by_material = sort(scene, mesh)
        turn = lambda values: values.reshape(len(by_material), -1)[by_material].reshape(values.shape)
        if mesh["normals"]:
            values = turn(scene.numbers(mesh["normals"], "<f4", 3))
            sizes = np.linalg.norm(values, axis=1, keepdims=True)
            yield mesh["name"] + " normals", np.where(sizes > 0.5, values / np.maximum(sizes, 1e-9), 0)
        for layer in mesh["coordinates"]:
            yield mesh["name"] + " coordinates", turn(scene.numbers(layer["values"], "<f4", 2))
        for shape in mesh["shapes"]:
            order = scene.numbers(mesh["corners"], "<i4")
            yield mesh["name"] + " " + shape["name"], turn(scene.numbers(shape["positions"], "<f4", 3)[order])


def check(folder, paths):
    bpy.ops.wm.read_homefile(use_empty=True)
    for path in paths:
        assert bpy.ops.import_scene.granny(filepath=path) == {"FINISHED"}
    written = str(Path(folder, Path(paths[-1]).stem + ".gr2"))
    result = bpy.ops.export_scene.granny(filepath=written)
    assert result == {"FINISHED"}
    rate = bpy.context.scene.render.fps
    old = [tool.read(path, rate)[0] for path in paths]
    new = [tool.read(written, rate)[0]]
    names = lambda scene: sorted(bone["name"] for own in scene.root["skeletons"] for bone in own["bones"])
    # Meshes without a model get one.
    used = {place for model in old[0].root["models"] for place in model["meshes"]}
    alone = sum(1 for place, mesh in enumerate(old[0].root["meshes"]) if mesh and place not in used)
    more = len(names(new[0])) - len(names(old[0]))
    assert more == alone and set(names(old[0])) <= set(names(new[0])), f"{more} more bones"
    all = [points for own in corners(old, 0).values() for points in own]
    if not all:
        return "no meshes"
    size = np.ptp(np.concatenate(all), axis=0).max()
    parts = np.linspace(0, 1, FRAMES)
    shown = max(away(in_blender(part), corners(old, part), size) for part in parts)
    kept = max(away(corners(new, part), corners(old, part, True), size) for part in parts)
    rest = 0, ""
    by_name = {}
    for name, values in layers(new[0]):
        by_name.setdefault(name, []).append(values)
    for name, values in layers(old[0]):
        # Blender finds normals for those that are 0.
        there = values.any(axis=1) if name.endswith("normals") else slice(None)
        fitting = [float(np.abs(a - values)[there].max(initial=0)) for a in by_name[name] if a.shape == values.shape]
        rest = max(rest, (min(fitting), name))
    said = "blender {:.6f} {}, file {:.6f} {}, corners {:.6f} {}".format(*shown, *kept, *rest)
    assert shown[0] < 0.002 and kept[0] < 0.004 and rest[0] < 0.02, said
    return said


def make():
    """A scene that comes from nowhere else, moved and mirrored in several ways."""
    bpy.ops.wm.read_homefile(use_empty=True)
    context, scene = bpy.context, bpy.context.scene
    armature = bpy.data.objects.new("Rig", bpy.data.armatures.new("Rig"))
    scene.collection.objects.link(armature)
    armature.location = 1, 2, 3
    context.view_layer.objects.active = armature
    bpy.ops.object.mode_set(mode="EDIT")
    above = None
    for i in range(3):
        bone = armature.data.edit_bones.new(f"bone {i}")
        bone.head, bone.tail, bone.roll = (0, 0, i), (0.1 * i, 0, i + 1), 0.3 * i
        bone.parent, above = above, bone
    bpy.ops.object.mode_set(mode="OBJECT")

    def grid(name, mirrored):
        mesh = bpy.data.meshes.new(name)
        points = [(x, 0, z) for z in range(4) for x in range(2)]
        mesh.from_pydata(points, [], [(z * 2, z * 2 + 1, z * 2 + 3, z * 2 + 2) for z in range(3)])
        layer = mesh.uv_layers.new(name="map")
        layer.uv.foreach_set("vector", [n for loop in mesh.loops for n in points[loop.vertex_index][::2]])
        thing = bpy.data.objects.new(name, mesh)
        scene.collection.objects.link(thing)
        thing.parent = armature
        thing.scale.x = -1 if mirrored else 1
        for i in range(3):
            thing.vertex_groups.new(name=f"bone {i}").add([i * 2, i * 2 + 1, i * 2 + 2, i * 2 + 3], 0.5, "ADD")
        thing.modifiers.new("Armature", "ARMATURE").object = armature
        return thing

    shaped = grid("Shaped", True)
    shaped.shape_key_add(name="Basis")
    key = shaped.shape_key_add(name="Wide")
    for point in key.data:
        point.co.x *= 2
    key.keyframe_insert("value", frame=1)
    key.value = 1
    key.keyframe_insert("value", frame=11)
    thick = grid("Thick", False)
    solid = thick.modifiers.new("Solidify", "SOLIDIFY")
    solid.thickness = 0.5
    thick.modifiers.move(1, 0)
    image = bpy.data.images.new("Paint", 8, 4)
    image.pixels.foreach_set([n for y in range(4) for x in range(8) for n in (x / 7, y / 3, 0, 1)])
    for name in "Red", "Blue":
        material = bpy.data.materials.new(name)
        thick.data.materials.append(material)
    thick.data.polygons[1].material_index = 1
    node = material.node_tree.nodes.new("ShaderNodeTexImage")
    node.image = image
    surface = next(n for n in material.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
    material.node_tree.links.new(node.outputs[0], surface.inputs["Base Color"])
    alone = bpy.data.objects.new("Alone", thick.data.copy())
    alone.location.x = 5
    scene.collection.objects.link(alone)
    posed = armature.pose.bones["bone 1"]
    posed.rotation_mode = "XYZ"
    for frame, turn, size in (1, 0, 1), (6, 0.8, 1.5), (11, 0, 1):
        posed.rotation_euler.x, posed.scale.y = turn, size
        posed.keyframe_insert("rotation_euler", frame=frame)
        posed.keyframe_insert("scale", frame=frame)
    armature.animation_data.action.name = "Wave"
    armature.animation_data.action.pose_markers.new("step").frame = 6
    scene.frame_start, scene.frame_end = 1, 11


def check_made(folder):
    make()
    written = str(Path(folder, "made.gr2"))
    shown = {}
    for part in 0, 0.5, 1:
        found = in_blender(part)
        shown[part] = {name: [np.unique(points.round(3), axis=0) for points in own] for name, own in found.items()}
    for options in {"axes": "Z", "textures": "RAW"}, {"units": 100, "tangents": True}, {"animations": "ALL"}:
        assert bpy.ops.export_scene.granny(filepath=written, **options) == {"FINISHED"}
        root = tool.read(written, 24)[0].root
        assert root["axes"]["up"] == ([0, 0, 1] if options.get("axes") else [0, 1, 0])
        assert [model["name"] for model in root["models"]] == ["Rig", "Alone"]
        assert [len(mesh["bones"]) for mesh in root["meshes"]] == [3, 3, 1]
        assert root["animations"][0]["name"] == "Wave" and root["animations"][0]["samples"] == 11
        said = root["animations"][0]["groups"][0]["texts"][0]["entries"]
        assert said[0][1] == "step" and abs(said[0][0] - 5 / 24) < 1e-5
        if options.get("animations"):
            continue
        bpy.ops.wm.read_homefile(use_empty=True)
        assert bpy.ops.import_scene.granny(filepath=written) == {"FINISHED"}
        for part, all in shown.items():
            found = in_blender(part)
            for name, own in all.items():
                points = np.unique(found[name][0].round(3), axis=0)
                far = [np.linalg.norm(own[0] - point, axis=1).min() for point in points]
                assert max(far) < 0.01, f"{name} is off by {max(far)} at {part}"
        thick = next(own for own in bpy.data.objects if own.get("granny_name") == "Thick")
        images = [n.image for m in thick.data.materials for n in m.node_tree.nodes if n.type == "TEX_IMAGE"]
        pixels = np.array(images[0].pixels).reshape(4, 8, 4)
        # S3TC has one line of colors for 4 by 4 pixels, and these go two ways.
        most = 0.01 if options.get("textures") == "RAW" else 0.3
        off = np.abs(pixels[3, 7] - [1, 1, 0, 1]).max()
        assert len(images) == 1 and off < most, f"{options} has {pixels[3, 7]}"
        area = lambda own: sum(p.normal.dot(p.center - Vector((0.5, 0, 1.5))) for p in own.data.polygons)
        assert area(thick) > 0, "inside out"
        make()
    return "a scene of its own"


folder, *files = sys.argv[sys.argv.index("--") + 1 :]
failed = 0
for file in ["", *files]:
    try:
        print("GOOD", file, check(folder, file.split("+")) if file else check_made(folder))
    except (AssertionError, RuntimeError, tool.Problem) as problem:
        failed += 1
        print("BAD ", file, str(problem).strip()[:300])
print(f"{len(files) + 1 - failed} good, {failed} bad")
sys.exit(1 if failed else 0)
