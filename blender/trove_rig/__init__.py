"""Imports and exports Granny 3D files with trove-rig-cli."""

import os

import bpy
from bpy.props import BoolProperty, CollectionProperty, EnumProperty, FloatProperty, StringProperty
from bpy_extras.io_utils import ExportHelper, ImportHelper

from . import load, save, tool


class Preferences(bpy.types.AddonPreferences):
    bl_idname = __package__

    program: StringProperty(
        name="trove-rig-cli",
        description="The command line tool of Trove-RIG. Leave it empty to find it by itself",
        subtype="FILE_PATH",
    )

    def draw(self, context):
        self.layout.prop(self, "program")


class Import(bpy.types.Operator, ImportHelper):
    """Load models and animations from Granny files"""

    bl_idname = "import_scene.granny"
    bl_label = "Import Granny"
    bl_options = {"UNDO", "PRESET"}

    filename_ext = ".gr2"
    filter_glob: StringProperty(default="*.gr2", options={"HIDDEN"})
    files: CollectionProperty(type=bpy.types.OperatorFileListElement, options={"HIDDEN", "SKIP_SAVE"})
    directory: StringProperty(subtype="DIR_PATH", options={"HIDDEN", "SKIP_SAVE"})
    onto: BoolProperty(
        name="Use Active Armature",
        description="Put animations without a mesh on the active armature if it has the same bones",
        default=True,
    )

    def invoke(self, context, event):
        return self.invoke_popup(context)

    def execute(self, context):
        paths = [os.path.join(self.directory, file.name) for file in self.files if file.name] or [self.filepath]
        sums = [0, 0, 0]
        for path in paths:
            try:
                found = load.Loader(context, path, lambda said: self.report({"WARNING"}, said)).load(self.onto)
            except tool.Problem as problem:
                self.report({"ERROR"}, str(problem))
                return {"FINISHED"} if any(sums) else {"CANCELLED"}
            sums = [a + b for a, b in zip(sums, found)]
        self.report({"INFO"}, "Imported {} armatures, {} meshes and {} animations".format(*sums))
        return {"FINISHED"}


class Export(bpy.types.Operator, ExportHelper):
    """Save armatures, meshes and animations as a Granny file"""

    bl_idname = "export_scene.granny"
    bl_label = "Export Granny"
    bl_options = {"PRESET"}

    filename_ext = ".gr2"
    filter_glob: StringProperty(default="*.gr2", options={"HIDDEN"})
    selected: BoolProperty(name="Selected Only", description="Leave out what is not selected", default=False)
    meshes: BoolProperty(name="Meshes", description="Export meshes", default=True)
    tangents: BoolProperty(name="Tangents", description="Add tangents and binormals to the vertices", default=False)
    textures: EnumProperty(
        name="Textures",
        items=[
            ("NONE", "Names Only", "Only write where the pictures are"),
            ("S3TC", "S3TC", "Put the pictures into the file, compressed for graphics cards"),
            ("RAW", "Uncompressed", "Put the pictures into the file as they are"),
        ],
        default="S3TC",
    )
    animations: EnumProperty(
        name="Animations",
        items=[
            ("NONE", "None", "Export no animation"),
            ("ACTIVE", "Current", "Export what plays now"),
            ("ALL", "All Actions", "Export every action of the armatures"),
        ],
        default="ACTIVE",
    )
    axes: EnumProperty(
        name="Axes",
        items=[
            ("FILE", "As Imported", "Use those of the file an armature was imported from, or else Y up"),
            ("Y", "Y Up", "Y is up and Z is towards the viewer"),
            ("Z", "Z Up", "Z is up like in Blender"),
        ],
        default="FILE",
    )
    units: FloatProperty(
        name="Units per Meter", description="Not used for axes as imported", default=1, min=0.0001, soft_max=1000
    )
    position_precision: FloatProperty(
        name="Position Error", description="How far animated positions can be off",
        default=0.0002, min=0.0000001, max=1, precision=5, unit="LENGTH",
    )
    turn_precision: FloatProperty(
        name="Rotation Error", description="How many degrees animated rotations can be off",
        default=0.05, min=0.001, max=10, precision=3,
    )
    size_precision: FloatProperty(
        name="Scale Error", description="How far animated scales and shape keys can be off",
        default=0.001, min=0.000001, max=1, precision=4,
    )

    def draw(self, context):
        layout = self.layout
        layout.use_property_split = True
        layout.use_property_decorate = False
        layout.prop(self, "selected")
        layout.prop(self, "axes")
        layout.prop(self, "units")
        for name, title, props in (
            ("mesh", "Meshes", ("meshes", "tangents", "textures")),
            ("animation", "Animation", ("animations", "position_precision", "turn_precision", "size_precision")),
        ):
            header, body = layout.panel("granny_" + name)
            header.label(text=title)
            if body:
                for prop in props:
                    body.prop(self, prop)

    def execute(self, context):
        try:
            found = save.Saver(context, self, lambda said: self.report({"WARNING"}, said)).save(self.filepath)
        except tool.Problem as problem:
            self.report({"ERROR"}, str(problem))
            return {"CANCELLED"}
        self.report({"INFO"}, "Exported {} models, {} meshes and {} animations".format(*found))
        return {"FINISHED"}


class Drop(bpy.types.FileHandler):
    bl_idname = "IO_FH_granny"
    bl_label = "Granny"
    bl_import_operator = Import.bl_idname
    bl_file_extensions = ".gr2"

    @classmethod
    def poll_drop(cls, context):
        return context.area and context.area.type in {"VIEW_3D", "OUTLINER"}


CLASSES = Preferences, Import, Export, Drop


def import_menu(self, context):
    self.layout.operator(Import.bl_idname, text="Granny (.gr2)")


def export_menu(self, context):
    self.layout.operator(Export.bl_idname, text="Granny (.gr2)")


def register():
    for own in CLASSES:
        bpy.utils.register_class(own)
    bpy.types.TOPBAR_MT_file_import.append(import_menu)
    bpy.types.TOPBAR_MT_file_export.append(export_menu)


def unregister():
    bpy.types.TOPBAR_MT_file_export.remove(export_menu)
    bpy.types.TOPBAR_MT_file_import.remove(import_menu)
    for own in reversed(CLASSES):
        bpy.utils.unregister_class(own)
