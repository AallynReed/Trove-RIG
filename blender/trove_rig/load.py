"""Granny files into Blender."""

import json
import re
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix

from . import maths, tool

MORPHS = 8
# The exporters of Max and Maya put the curves of all meshes into one group.
CURVES = "MorphCurves"


def array(m):
    return np.array([row[:] for row in m])


def rest_of(bone):
    """Where a bone rests for Granny, which can also have a scale."""
    own = bone.get("granny_rest")
    return np.array(own).reshape(4, 4) if own else array(bone.matrix_local)


def local_of(bone):
    """Where a bone is next to its parent if nothing moves it."""
    own = bone.get("granny_local")
    if own:
        return np.array(own).reshape(4, 4)
    return np.linalg.inv(rest_of(bone.parent)) @ rest_of(bone) if bone.parent else rest_of(bone)


def short(path):
    return re.split(r"[\\/]", path)[-1]


def skew(m):
    """How far from square the axes are, for those that aren't scaled to nothing."""
    left = maths.take_apart(m)[2]
    return np.abs(left - left * np.eye(3)).max()


class Loader:
    def __init__(self, context, path, warn):
        render = context.scene.render
        self.context = context
        self.warn = warn
        self.path = Path(path)
        self.rate = render.fps / render.fps_base
        self.scene, warnings = tool.read(path, self.rate)
        self.root = self.scene.root
        for warning in warnings:
            warn(warning)
        self.materials = {}
        self.images = {}
        self.armatures = []
        self.meshes = []

    def load(self, onto):
        root = self.root
        self.collection = bpy.data.collections.new(self.path.stem)
        target = self.context.object if onto and not any(root["meshes"]) and root["animations"] else None
        if target and target.type == "ARMATURE" and self.fits(target):
            self.armatures.append((target.get("granny_name", target.name), target, None))
        else:
            self.context.scene.collection.children.link(self.collection)
            models = root["models"]
            used = {model["skeleton"] for model in models}
            place = {"position": [0, 0, 0], "orientation": [0, 0, 0, 1], "scale_shear": np.eye(3).tolist()}
            for i, skeleton in enumerate(root["skeletons"]):
                if i not in used:
                    models.append({"name": skeleton["name"], "skeleton": i, "placement": place, "meshes": []})
            placed = {mesh for model in models for mesh in model["meshes"]}
            alone = [i for i, mesh in enumerate(root["meshes"]) if mesh and i not in placed]
            for model in models:
                self.model(model)
            for mesh in alone:
                self.mesh(mesh, None, {})
        for animation in root["animations"]:
            self.animation(animation)
        if not self.collection.objects:
            bpy.data.collections.remove(self.collection)
        made = sum(own[1] is not target for own in self.armatures)
        return made, len(self.meshes), len(root["animations"])

    def fits(self, armature):
        names = {bone.get("granny_name", bone.name) for bone in armature.data.bones}
        groups = [group for animation in self.root["animations"] for group in animation["groups"]]
        return any(track["name"] in names for group in groups for track in group["tracks"])

    def add(self, name, data):
        made = bpy.data.objects.new(name, data)
        self.collection.objects.link(made)
        return made

    def model(self, model):
        armature, names = None, {}
        if model["skeleton"] is not None:
            skeleton = self.root["skeletons"][model["skeleton"]]
            armature, names = self.armature(model["name"], skeleton)
            shift = np.linalg.inv(np.array(armature.get("granny_shift", np.eye(4).ravel())).reshape(4, 4))
            armature.matrix_world = Matrix(maths.matrix(model["placement"]) @ shift)
            self.armatures.append((model["name"], armature, skeleton["name"]))
        for mesh in model["meshes"]:
            if mesh is not None and self.root["meshes"][mesh]:
                self.mesh(mesh, armature, names)

    def armature(self, name, skeleton):
        bones = skeleton["bones"]
        made = self.add(name, bpy.data.armatures.new(skeleton["name"]))
        made["granny_name"] = name
        made["granny_skeleton"] = skeleton["name"]
        if self.root["axes"]:
            made["granny_axes"] = json.dumps(self.root["axes"])
        if not bones:
            return made, {}
        # Granny's rows are columns here.
        inverses = np.array([bone["inverse"] for bone in bones]).reshape(-1, 4, 4).swapaxes(1, 2)
        rests = np.linalg.inv(inverses)
        heads = rests[:, :3, 3]
        size = np.ptp(heads, axis=0).max() if len(bones) > 1 else 0
        parents = [bone["parent"] for bone in bones]
        lengths = np.zeros(len(bones))
        for i, parent in enumerate(parents):
            if parent is not None:
                lengths[parent] = max(lengths[parent], np.linalg.norm(heads[i] - heads[parent]))
        least = size * 0.02 or 0.1
        for i, parent in enumerate(parents):
            if lengths[i] < least:
                lengths[i] = max(least, lengths[parent] * 0.5 if parent is not None else 0)

        straight = rests.copy()
        straight[:, :3, :3] = maths.nearest_rotation(rests[:, :3, :3])
        view = self.context.view_layer
        if self.context.mode != "OBJECT":
            bpy.ops.object.mode_set(mode="OBJECT")
        view.objects.active = made
        bpy.ops.object.mode_set(mode="EDIT")
        names = []
        for i, bone in enumerate(bones):
            edit = made.data.edit_bones.new(bone["name"] or f"bone{i}")
            edit.tail = (0, lengths[i], 0)
            edit.matrix = Matrix(straight[i])
            if parents[i] is not None:
                edit.parent = made.data.edit_bones[names[parents[i]]]
            names.append(edit.name)
        bpy.ops.object.mode_set(mode="OBJECT")
        for i, (bone, name) in enumerate(zip(bones, names)):
            own = made.data.bones[name]
            own["granny_name"] = bone["name"]
            own["granny_index"] = i
            if not np.allclose(rests[i], straight[i], atol=1e-4):
                own["granny_rest"] = rests[i].ravel().tolist()
        self.pose(made, bones, names, rests, inverses)
        by_name = {}
        for bone, name in zip(bones, names):
            by_name.setdefault(bone["name"].lower(), name)
        return made, by_name

    def pose(self, armature, bones, names, rests, inverses):
        """Meshes can be bound somewhere else than where the bones rest."""
        worlds = []
        for bone in bones:
            local = maths.matrix(bone)
            worlds.append(local if bone["parent"] is None else worlds[bone["parent"]] @ local)
        moves = np.array(worlds) @ inverses
        size = max(np.ptp(rests[:, :3, 3], axis=0).max(), np.abs(rests[0, :3, 3]).max(), 0.01)
        near = np.full((4, 4), 1e-3)
        near[:3, 3] *= size
        if (np.abs(moves - np.eye(4)) < near).all():
            return
        if (np.abs(moves - moves[0]) < near).all():
            # All in the same place: the model is there instead.
            armature["granny_shift"] = np.linalg.inv(moves[0]).ravel().tolist()
            return
        for bone, name, move, rest in zip(bones, names, moves, rests):
            own = armature.data.bones[name]
            own["granny_local"] = maths.matrix(bone).ravel().tolist()
            posed = armature.pose.bones[name]
            posed.rotation_mode = "QUATERNION"
            basis = np.linalg.inv(array(own.matrix_local)) @ move @ array(own.matrix_local)
            if own.parent:
                above = moves[bone["parent"]] @ array(own.parent.matrix_local)
                offset = np.linalg.inv(array(own.parent.matrix_local)) @ array(own.matrix_local)
                basis = np.linalg.inv(above @ offset) @ move @ array(own.matrix_local)
            posed.matrix_basis = Matrix(basis)

    def mesh(self, place, armature, names):
        own = self.root["meshes"][place]
        numbers = self.scene.numbers
        positions = numbers(own["positions"], "<f4")
        corners = numbers(own["corners"], "<i4")
        count = len(corners) // 3
        mesh = bpy.data.meshes.new(own["name"])
        mesh.vertices.add(len(positions) // 3)
        mesh.vertices.foreach_set("co", positions)
        mesh.loops.add(len(corners))
        mesh.loops.foreach_set("vertex_index", corners)
        mesh.polygons.add(count)
        mesh.polygons.foreach_set("loop_start", np.arange(0, count * 3, 3, dtype="<i4"))
        for material in own["materials"]:
            mesh.materials.append(self.material(material))
        mesh.polygons.foreach_set("material_index", numbers(own["triangle_materials"], "<i4"))
        mesh.update(calc_edges=True)
        for layer in own["coordinates"]:
            values = numbers(layer["values"], "<f4", 2).copy()
            values[:, 1] = 1 - values[:, 1]
            made = mesh.uv_layers.new(name=layer["name"])
            if made is None:
                self.warn(f"{own['name']} has more texture coordinates than Blender can take")
                break
            made.uv.foreach_set("vector", values.ravel())
        for layer in own["colors"]:
            made = mesh.color_attributes.new(layer["name"], "BYTE_COLOR", "CORNER")
            made.data.foreach_set("color_srgb", numbers(layer["values"], "<f4"))
        if own["normals"]:
            mesh.normals_split_custom_set(numbers(own["normals"], "<f4", 3).tolist())

        made = self.add(own["name"], mesh)
        made["granny_name"] = own["name"]
        self.meshes.append((own["name"], made))
        if own["shapes"]:
            made.shape_key_add(name="Basis", from_mix=False)
            for shape in own["shapes"]:
                key = made.shape_key_add(name=shape["name"], from_mix=False)
                key.value = 0
                key.data.foreach_set("co", numbers(shape["positions"], "<f4"))
        if armature:
            made.parent = armature
            made.modifiers.new("Armature", "ARMATURE").object = armature
        self.weights(made, own, names)

    def weights(self, made, own, names):
        width = own["bones_per_point"]
        bones = self.scene.numbers(own["point_bones"], "<i4", width)
        weights = self.scene.numbers(own["point_weights"], "<f4", width)
        for i, bone in enumerate(own["bones"]):
            if names and bone.lower() not in names:
                self.warn(f"{own['name']} is moved by {bone}, which its skeleton doesn't have")
            group = made.vertex_groups.new(name=names.get(bone.lower(), bone))
            points, at = np.nonzero((bones == i) & (weights > 0))
            values = weights[points, at]
            for value in np.unique(values):
                group.add(points[values == value].tolist(), float(value), "ADD")

    def material(self, place):
        if place is None:
            return None
        if place not in self.materials:
            own = self.root["materials"][place]
            made = bpy.data.materials.new(own["name"])
            made["granny_name"] = own["name"]
            image = self.image(own["texture"]) if own["texture"] is not None else None
            if image:
                nodes, links = made.node_tree.nodes, made.node_tree.links
                surface = next(node for node in nodes if node.type == "BSDF_PRINCIPLED")
                node = nodes.new("ShaderNodeTexImage")
                node.image = image
                node.location = (surface.location.x - 320, surface.location.y)
                links.new(node.outputs["Color"], surface.inputs["Base Color"])
                if image.get("granny_alpha"):
                    links.new(node.outputs["Alpha"], surface.inputs["Alpha"])
            self.materials[place] = made
        return self.materials[place]

    def image(self, place):
        if place not in self.images:
            own = self.root["textures"][place]
            made = None
            if own["pixels"]:
                size = own["width"], own["height"]
                pixels = self.scene.numbers(own["pixels"], "u1").reshape(size[1], size[0], 4)
                made = bpy.data.images.new(short(own["name"]) or "texture", *size, alpha=True)
                made["granny_alpha"] = bool((pixels[..., 3] < 255).any())
                made.pixels.foreach_set((pixels[::-1].astype("<f4") / 255).ravel())
                made.pack()
            elif own["name"]:
                beside = self.path.with_name(short(own["name"]))
                if beside.is_file():
                    made = bpy.data.images.load(str(beside), check_existing=True)
                else:
                    self.warn(f"The texture {own['name']} is not in the file and not beside it")
            if made:
                made["granny_name"] = own["name"]
            self.images[place] = made
        return self.images[place]

    def animation(self, animation):
        for group in animation["groups"]:
            if group["morphs"] or group["name"] == CURVES:
                self.shapes(animation, group)
                continue
            if not group["tracks"] and not group["texts"]:
                continue
            armature = self.armature_for(group["name"])
            if armature:
                self.action(animation, group, armature)
            else:
                self.warn(f"There is no skeleton for the tracks of {group['name']}")
        scene = self.context.scene
        if animation is self.root["animations"][0]:
            scene.frame_start, scene.frame_end = 1, max(1, animation["samples"])
            scene.frame_set(1)

    def armature_for(self, name):
        for place in 0, 2:
            for own in self.armatures:
                if own[place] and own[place].lower() == name.lower():
                    return own[1]
        return self.armatures[0][1] if len(self.armatures) == 1 else None

    def new_action(self, animation, group, owner):
        name = animation["name"] or self.path.stem
        action = bpy.data.actions.new(short(name))
        action.use_fake_user = True
        action["granny_name"] = name
        action["granny_flags"] = str(group["flags"])
        action["granny_loop"] = group["loop_translation"]
        action["granny_placement"] = json.dumps(group["placement"])
        for track in group["texts"]:
            for time, said in track["entries"]:
                marker = action.pose_markers.new(said)
                marker.frame = round(time * self.rate) + 1
        slot = action.slots.new(owner.id_type, owner.name)
        strip = action.layers.new("Layer").strips.new(type="KEYFRAME")
        data = owner.animation_data or owner.animation_data_create()
        if data.action is None or animation is self.root["animations"][0]:
            data.action = action
            data.action_slot = slot
        return strip.channelbag(slot, ensure=True)

    def curve(self, bag, path, index, values, group=None):
        made = bag.fcurves.new(path, index=index, group_name=group or "")
        if np.ptp(values) < 1e-7:
            values = values[:1]
        made.keyframe_points.add(len(values))
        points = np.empty((len(values), 2), "<f4")
        points[:, 0] = np.arange(len(values)) + 1
        points[:, 1] = values
        made.keyframe_points.foreach_set("co", points.ravel())
        linear = bpy.types.Keyframe.bl_rna.properties["interpolation"].enum_items["LINEAR"].value
        made.keyframe_points.foreach_set("interpolation", np.full(len(values), linear, "<i4"))
        made.update()

    def action(self, animation, group, armature):
        count = animation["samples"]
        bones = sorted(armature.data.bones, key=lambda bone: len(bone.parent_recursive))
        tracks = {track["name"]: track for track in group["tracks"]}
        numbers = self.scene.numbers
        bag = self.new_action(animation, group, armature)
        places, fixes, sheared = {}, {}, []
        for bone in bones:
            name = bone.name
            parent = bone.parent.name if bone.parent else None
            rest, straight = rest_of(bone), array(bone.matrix_local)
            track = tracks.pop(bone.get("granny_name", name), None)
            if track:
                local = maths.matrices(
                    numbers(track["positions"], "<f4", 3),
                    numbers(track["orientations"], "<f4", 4),
                    numbers(track["scale_shears"], "<f4", 9),
                )
            else:
                local = np.broadcast_to(local_of(bone), (count, 4, 4))
            # Blender's bones have no scale at rest, so what moves the vertices has to be the same.
            fixes[name] = np.linalg.inv(rest) @ straight
            local = local @ fixes[name]
            back = np.linalg.inv(straight)
            if parent:
                local = np.linalg.inv(fixes[parent]) @ local
                back = back @ array(bone.parent.matrix_local)
            elif track and armature.get("granny_shift"):
                local = np.array(armature["granny_shift"]).reshape(4, 4) @ local
            places[name] = places[parent] @ local if parent else local
            if not track and not any(name in bone for name in ("granny_rest", "granny_local")):
                continue
            basis, off = self.inherit(bone, places[name], places.get(parent), back @ local)
            if off > 0.002:
                sheared.append(name)
            position, orientation, scale = maths.take_apart(basis)
            path = f'pose.bones["{bpy.utils.escape_identifier(name)}"].'
            armature.pose.bones[name].rotation_mode = "QUATERNION"
            for i in range(3):
                self.curve(bag, path + "location", i, position[:, i], name)
            for i, own in enumerate((3, 0, 1, 2)):
                self.curve(bag, path + "rotation_quaternion", i, orientation[:, own], name)
            for i in range(3):
                self.curve(bag, path + "scale", i, scale[:, i, i], name)
        if sheared:
            self.warn(f"{animation['name']} skews {len(sheared)} bones, which Blender can't do: {', '.join(sheared[:5])}")
        if tracks:
            self.warn(f"{armature.name} doesn't have {len(tracks)} of the bones in {animation['name']}")

    def inherit(self, bone, places, parents, full):
        """What a bone does on its own, and how much of that is a skew.

        Bones that were made in Maya often don't take on the scale of their parent, and look skewed if they do.
        """
        if not bone.parent:
            return full, skew(full)
        if np.allclose(maths.sizes(parents), 1, atol=1e-4):
            return self.free(bone, places, parents) if bone.inherit_scale == "NONE" else full, 0
        off = skew(full)
        if bone.inherit_scale == "FULL" and off > 1e-4 and not bone.get("granny_scaled"):
            bone.inherit_scale = "NONE"
            free = self.free(bone, places, parents)
            if skew(free) < off:
                bone["granny_scaled"] = True
                return free, skew(free)
            bone.inherit_scale = "FULL"
        # Other animations on this armature count on it from now on.
        bone["granny_scaled"] = True
        if bone.inherit_scale == "FULL":
            return full, off
        free = self.free(bone, places, parents)
        return free, skew(free)

    def free(self, bone, places, parents):
        rest, parent_rest = bone.matrix_local, bone.parent.matrix_local
        found = [
            bone.convert_local_to_pose(
                Matrix(place), rest, parent_matrix=Matrix(parent), parent_matrix_local=parent_rest, invert=True
            )
            for place, parent in zip(places, parents)
        ]
        return np.array([array(own) for own in found])

    def shapes(self, animation, group):
        shared = group["name"] == CURVES
        # Max counts up to 100.
        whole = 100 if shared and (self.root["source"] or "").lower().endswith(".max") else 1
        found = False
        for name, made in self.meshes:
            keys = made.data.shape_keys
            if not keys or not (shared or name.lower() == group["name"].lower()):
                continue
            own = [v for v in group["vectors"] if v["width"] == 1 and v["name"] in keys.key_blocks]
            if not own:
                continue
            found = True
            bag = self.new_action(animation, group, keys)
            for vector in own:
                values = self.scene.numbers(vector["values"], "<f4") / whole
                key = keys.key_blocks[vector["name"]]
                # Blender doesn't go past these.
                key.slider_min = min(key.slider_min, values.min())
                key.slider_max = max(key.slider_max, values.max())
                path = f'key_blocks["{bpy.utils.escape_identifier(vector["name"])}"].value'
                self.curve(bag, path, 0, values)
        if not found:
            self.warn(f"No mesh has the shapes that {group['name']} moves")
