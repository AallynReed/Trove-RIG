"""Blender's objects into Granny files."""

import json

import bpy
import numpy as np

from . import maths, tool
from .load import MORPHS, array

MOST = 4
IDENTITY = {"position": [0, 0, 0], "orientation": [0, 0, 0, 1], "scale_shear": [1, 0, 0, 0, 1, 0, 0, 0, 1]}
Y_UP = {"right": [1, 0, 0], "up": [0, 1, 0], "back": [0, 0, 1]}
Z_UP = {"right": [1, 0, 0], "up": [0, 0, 1], "back": [0, -1, 0]}


def named(own):
    return own.get("granny_name") or own.name


def placed(m):
    position, orientation, scale = maths.take_apart(m)
    return {
        "position": position.tolist(),
        "orientation": orientation.tolist(),
        "scale_shear": scale.ravel().tolist(),
    }


def read(items, name, width, kind="<f4"):
    values = np.empty(len(items) * width, kind)
    items.foreach_get(name, values)
    return values.reshape(-1, width) if width > 1 else values


def ordered(armature):
    """Parents first, and otherwise as they were in the file they came from."""
    order = {bone.name: bone.get("granny_index", 1 << 30) for bone in armature.data.bones}
    left = sorted((bone for bone in armature.data.bones if not bone.parent), key=lambda b: order[b.name])
    done = []
    while left:
        bone = min(left, key=lambda b: order[b.name])
        left.remove(bone)
        left.extend(bone.children)
        done.append(bone)
    return done


def armature_of(thing):
    for modifier in thing.modifiers:
        if modifier.type == "ARMATURE" and modifier.object:
            return modifier.object
    parent = thing.parent
    return parent if parent and parent.type == "ARMATURE" else None


class Saver:
    def __init__(self, context, options, warn):
        self.context = context
        self.options = options
        self.warn = warn
        self.numbers = tool.Numbers()
        self.materials, self.textures = [], []
        self.known = {}
        self.skeletons, self.meshes, self.models, self.animations = [], [], [], []
        self.shapes = {}

    def save(self, path):
        context, options = self.context, self.options
        things = context.selected_objects if options.selected else context.visible_objects
        armatures = [thing for thing in things if thing.type == "ARMATURE"]
        meshes = [thing for thing in things if thing.type == "MESH"]
        for thing in meshes:
            armature = armature_of(thing)
            if armature and armature not in armatures:
                armatures.append(armature)
        if not armatures and not meshes:
            raise tool.Problem("There is no armature or mesh to export.")
        mode = context.mode
        if mode != "OBJECT":
            bpy.ops.object.mode_set(mode="OBJECT")
        for armature in armatures:
            own = [thing for thing in meshes if armature_of(thing) is armature]
            self.model(armature, own if options.meshes else [])
        if options.meshes:
            for thing in meshes:
                if not armature_of(thing):
                    self.alone(thing)
        if options.animations != "NONE":
            self.all_animations(armatures)
        root = {
            "blender": bpy.app.version_string,
            "source": bpy.data.filepath,
            "axes": self.axes(armatures),
            "tangents": options.tangents,
            "precision": {
                "position": options.position_precision,
                "turn": options.turn_precision,
                "size": options.size_precision,
            },
            "textures": self.textures,
            "materials": self.materials,
            "skeletons": self.skeletons,
            "meshes": self.meshes,
            "models": self.models,
            "animations": self.animations,
        }
        for warning in tool.write(path, root, self.numbers):
            self.warn(warning)
        return len(self.models), len(self.meshes), len(self.animations)

    def axes(self, armatures):
        options = self.options
        if options.axes == "FILE":
            found = {own["granny_axes"] for own in armatures if own.get("granny_axes")}
            if len(found) > 1:
                raise tool.Problem("The armatures come from files with different axes. Choose which ones to use.")
            if found:
                return json.loads(found.pop())
        return {**(Z_UP if options.axes == "Z" else Y_UP), "units_per_meter": options.units}

    def model(self, armature, meshes):
        bones = ordered(armature)
        if not bones:
            raise tool.Problem(f"{armature.name} has no bones.")
        places = {bone.name: i for i, bone in enumerate(bones)}
        made = []
        for bone in bones:
            rest = array(bone.matrix_local)
            parent = bone.parent
            if parent:
                rest = np.linalg.inv(array(parent.matrix_local)) @ rest
            made.append({"name": named(bone), "parent": places[parent.name] if parent else None, **placed(rest)})
        self.skeletons.append({"name": armature.get("granny_skeleton") or named(bones[0]), "bones": made})
        world = array(armature.matrix_world)
        self.models.append(
            {
                "name": named(armature),
                "skeleton": len(self.skeletons) - 1,
                "placement": placed(world),
                "meshes": [self.mesh(thing, np.linalg.inv(world), armature) for thing in meshes],
            }
        )

    def alone(self, thing):
        name = named(thing)
        self.skeletons.append({"name": name, "bones": [{"name": name, "parent": None, **IDENTITY}]})
        self.models.append(
            {
                "name": name,
                "skeleton": len(self.skeletons) - 1,
                "placement": placed(array(thing.matrix_world)),
                "meshes": [self.mesh(thing, np.linalg.inv(array(thing.matrix_world)), None)],
            }
        )

    def mesh(self, thing, to_model, armature):
        keys = thing.data.shape_keys
        shaped = keys and len(keys.key_blocks) > 1
        others = [m for m in thing.modifiers if m.show_viewport and m.type != "ARMATURE"]
        if shaped and others:
            self.warn(f"{thing.name} has shape keys, so its modifiers are left out")
        # What the modifiers make, before the armature moves it.
        hidden = [m for m in thing.modifiers if m.show_viewport and (shaped or m.type == "ARMATURE")]
        for modifier in hidden:
            modifier.show_viewport = False
        values = [key.value for key in keys.key_blocks] if shaped else []
        for key in keys.key_blocks if shaped else []:
            key.value = 0
        try:
            graph = self.context.evaluated_depsgraph_get()
            graph.update()
            made = thing.evaluated_get(graph)
            data = made.to_mesh(preserve_all_data_layers=True, depsgraph=graph)
            try:
                own = self.shape(thing, data, to_model @ array(thing.matrix_world), armature, shaped)
            finally:
                made.to_mesh_clear()
        finally:
            for modifier in hidden:
                modifier.show_viewport = True
            for key, value in zip(keys.key_blocks if shaped else [], values):
                key.value = value
        self.meshes.append(own)
        if shaped:
            self.shapes[thing] = own["name"]
        return len(self.meshes) - 1

    def shape(self, thing, data, to_model, armature, shaped):
        data.calc_loop_triangles()
        triangles = data.loop_triangles
        if not len(triangles):
            raise tool.Problem(f"{thing.name} has no faces.")
        loops = read(triangles, "loops", 3, "<i4")
        if np.linalg.det(to_model[:3, :3]) < 0:
            loops = loops[:, ::-1]
        loops = loops.ravel()
        turn = np.linalg.inv(to_model[:3, :3]).T

        def points(values):
            return values @ to_model[:3, :3].T + to_model[:3, 3]

        def directions(values):
            values = values[loops] @ turn.T
            size = np.linalg.norm(values, axis=1, keepdims=True)
            return values / np.where(size > 0, size, 1)

        numbers = self.numbers
        normals = directions(read(data.corner_normals, "vector", 3))
        coordinates = []
        for layer in data.uv_layers:
            values = read(layer.uv, "vector", 2)[loops]
            values[:, 1] = 1 - values[:, 1]
            coordinates.append({"name": layer.name, "values": numbers.add(values)})
        corners = read(data.loops, "vertex_index", 1, "<i4")[loops]
        colors = []
        for layer in data.color_attributes:
            at = corners if layer.domain == "POINT" else loops
            colors.append({"name": layer.name, "values": numbers.add(read(layer.data, "color_srgb", 4)[at])})
        shapes = []
        if shaped:
            blocks = thing.data.shape_keys.key_blocks
            before = np.array(blocks[0].normals_split_get(), "<f4").reshape(-1, 3)
            for key in blocks[1:]:
                after = np.array(key.normals_split_get(), "<f4").reshape(-1, 3)
                turned = normals + directions(after) - directions(before)
                positions = points(read(key.data, "co", 3))
                shapes.append(
                    {"name": key.name, "positions": numbers.add(positions), "normals": numbers.add(turned)}
                )
        count = max(1, len(data.materials))
        materials = np.minimum(read(triangles, "material_index", 1, "<i4"), count - 1)
        bones, width, own_bones, weights = self.weights(thing, data, armature)
        return {
            "name": named(thing),
            "materials": [self.material(material) for material in data.materials],
            "bones": bones,
            "positions": numbers.add(points(read(data.vertices, "co", 3))),
            "corners": numbers.add(corners, "<i4"),
            "triangle_materials": numbers.add(materials, "<i4"),
            "normals": numbers.add(normals),
            "coordinates": coordinates,
            "colors": colors,
            "bones_per_point": width,
            "point_bones": numbers.add(own_bones, "<i4"),
            "point_weights": numbers.add(weights),
            "shapes": shapes,
        }

    def weights(self, thing, data, armature):
        count = len(data.vertices)
        still = np.zeros(count, "<i4"), np.ones(count, "<f4")
        if not armature:
            return [named(thing)], 1, *still
        if thing.parent_type == "BONE" and thing.parent_bone:
            return [named(armature.data.bones[thing.parent_bone])], 1, *still
        bones = {}
        for group in thing.vertex_groups:
            bone = armature.data.bones.get(group.name)
            if bone and bone.use_deform:
                bones[group.index] = bone
        own_bones, weights = np.zeros((count, MOST), "<i4"), np.zeros((count, MOST), "<f4")
        lost = 0
        for i, vertex in enumerate(data.vertices):
            own = [(g.weight, g.group) for g in vertex.groups if g.weight > 0 and g.group in bones]
            own = sorted(own, reverse=True)[:MOST]
            lost += not own
            whole = sum(weight for weight, _ in own)
            for at, (weight, group) in enumerate(own):
                own_bones[i, at], weights[i, at] = group, weight / whole
        if lost:
            raise tool.Problem(f"No bone moves {lost} of the vertices in {thing.name}. Give them weights first.")
        used = np.unique(own_bones[weights > 0])
        order = {bone.name: i for i, bone in enumerate(ordered(armature))}
        used = sorted(used.tolist(), key=lambda group: order[bones[group].name])
        to = np.zeros(max(used) + 1, "<i4")
        to[used] = np.arange(len(used))
        own_bones = np.where(weights > 0, to[np.minimum(own_bones, len(to) - 1)], 0)
        return [named(bones[group]) for group in used], MOST, own_bones, weights

    def material(self, material):
        if material is None:
            return None
        if material not in self.known:
            own = {"name": named(material), "texture": self.texture(material)}
            self.known[material] = len(self.materials)
            self.materials.append(own)
        return self.known[material]

    def texture(self, material):
        nodes = material.node_tree.nodes if material.node_tree else []
        surface = next((node for node in nodes if node.type == "BSDF_PRINCIPLED"), None)
        links = surface.inputs["Base Color"].links if surface else []
        node = links[0].from_node if links else None
        image = node.image if node and node.type == "TEX_IMAGE" else None
        if not image:
            return None
        if image not in self.known:
            own = {"name": image.get("granny_name") or bpy.path.abspath(image.filepath) or image.name}
            width, height = image.size
            if self.options.textures != "NONE" and width and height:
                pixels = np.empty(width * height * 4, "<f4")
                image.pixels.foreach_get(pixels)
                pixels = np.rint(np.clip(pixels, 0, 1) * 255).astype("u1").reshape(height, width, 4)[::-1]
                own.update(
                    width=width, height=height, pixels=self.numbers.add(pixels, "u1"),
                    format=self.options.textures.lower(),
                )
            self.known[image] = len(self.textures)
            self.textures.append(own)
        return self.known[image]

    def all_animations(self, armatures):
        scene = self.context.scene
        owners = armatures + [thing.data.shape_keys for thing in self.shapes]
        before = [(own.animation_data, own.animation_data.action, own.animation_data.action_slot)
                  for own in owners if own.animation_data]
        frame, part = scene.frame_current, scene.frame_subframe
        try:
            if self.options.animations == "ACTIVE":
                self.active(armatures)
            else:
                for armature in armatures:
                    for action, slot in self.actions(armature):
                        data = armature.animation_data or armature.animation_data_create()
                        data.action = action
                        data.action_slot = slot
                        self.animation(action.get("granny_name") or action.name, [(armature, action)], [], [action])
        finally:
            for data, action, slot in before:
                data.action = action
                if action:
                    data.action_slot = slot
            scene.frame_set(frame, subframe=part)

    def actions(self, armature):
        names = {bone.name for bone in armature.data.bones}
        for action in bpy.data.actions:
            for slot in action.slots:
                if slot.target_id_type not in {"OBJECT", "UNSPECIFIED"}:
                    continue
                curves = [curve for layer in action.layers for strip in layer.strips
                          for bag in [strip.channelbag(slot)] if bag for curve in bag.fcurves]
                paths = {curve.data_path for curve in curves}
                if any(path.startswith('pose.bones["') and
                       bpy.utils.unescape_identifier(path[12:path.rindex('"]')]) in names for path in paths):
                    yield action, slot
                    break

    def active(self, armatures):
        def action_of(own):
            return own.animation_data.action if own.animation_data else None

        moving = [(armature, action_of(armature)) for armature in armatures]
        moving = [own for own in moving if own[1] or (own[0].animation_data and own[0].animation_data.nla_tracks)]
        shapes = [thing for thing in self.shapes if thing.data.shape_keys.animation_data]
        found = [own[1] for own in moving] + [action_of(thing.data.shape_keys) for thing in shapes]
        actions = [action for action in found if action]
        if moving or shapes:
            name = (actions[0].get("granny_name") or actions[0].name) if actions else self.context.scene.name
            self.animation(name, moving, shapes, actions if len(actions) == len(found) else [])

    def animation(self, name, moving, shapes, actions):
        """Without actions the frames of the scene count."""
        scene = self.context.scene
        ranges = [action.frame_range for action in actions] or [(scene.frame_start, scene.frame_end)]
        first = int(np.floor(min(own[0] for own in ranges)))
        last = int(np.ceil(max(own[1] for own in ranges)))
        count = max(2, last - first + 1)
        rate = scene.render.fps / scene.render.fps_base
        bones = [ordered(armature) for armature, _ in moving]
        poses, own_poses = ([np.empty((count, len(own), 4, 4)) for own in bones] for _ in range(2))
        values = [np.empty((count, len(thing.data.shape_keys.key_blocks) - 1)) for thing in shapes]
        for i in range(count):
            scene.frame_set(first + i)
            graph = self.context.evaluated_depsgraph_get()
            for (armature, _), own, pose in zip(moving, bones, zip(poses, own_poses)):
                posed = armature.evaluated_get(graph).pose.bones
                pose[0][i] = [array(posed[bone.name].matrix) for bone in own]
                pose[1][i] = [array(posed[bone.name].matrix_basis) for bone in own]
            for thing, own in zip(shapes, values):
                keys = thing.data.shape_keys.evaluated_get(graph).key_blocks
                own[i] = [key.value for key in keys[1:]]
        groups = []
        for (armature, action), own, pose, own_pose in zip(moving, bones, poses, own_poses):
            places = {bone.name: i for i, bone in enumerate(own)}
            tracks = []
            for i, bone in enumerate(own):
                local = pose[:, i]
                if bone.parent:
                    parent = pose[:, places[bone.parent.name]]
                    rest = np.linalg.inv(array(bone.parent.matrix_local)) @ array(bone.matrix_local)
                    # Nothing can be seen from a parent that is scaled to nothing.
                    gone = maths.sizes(parent).min(axis=1) < 1e-4
                    parent = np.where(gone[:, None, None], np.eye(4), parent)
                    seen = np.linalg.inv(parent) @ local
                    local = np.where(gone[:, None, None], rest @ own_pose[:, i], seen)
                position, orientation, scale = maths.take_apart(local)
                tracks.append(
                    {
                        "name": named(bone),
                        "positions": self.numbers.add(position),
                        "orientations": self.numbers.add(orientation),
                        "scale_shears": self.numbers.add(scale),
                    }
                )
            entries = [[(marker.frame - first) / rate, marker.name] for marker in action.pose_markers] if action else []
            groups.append(self.group(named(armature), action, tracks, [], entries))
        for thing, own in zip(shapes, values):
            keys = thing.data.shape_keys
            vectors = [
                {"name": key.name, "key": 0, "width": 1, "values": self.numbers.add(own[:, i])}
                for i, key in enumerate(keys.key_blocks[1:])
            ]
            groups.append(self.group(self.shapes[thing], None, [], vectors, []) | {"flags": MORPHS})
        self.animations.append({"name": name, "rate": rate, "samples": count, "groups": groups})

    def group(self, name, action, tracks, vectors, entries):
        kept = action if action and "granny_flags" in action else None
        return {
            "name": name,
            "flags": int(kept["granny_flags"]) if kept else 0,
            "placement": json.loads(kept["granny_placement"]) if kept else IDENTITY,
            "loop_translation": list(kept["granny_loop"]) if kept else [0, 0, 0],
            "tracks": tracks,
            "vectors": vectors,
            "texts": [{"name": "notes", "entries": sorted(entries)}] if entries else [],
        }
