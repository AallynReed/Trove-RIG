//! The types that the original comes with. Vertex types are left out, their names say what is in them.

use crate::tree::Kind::{self, *};

pub(super) struct Row {
    pub name: &'static str,
    pub kind: Kind,
    pub width: i32,
    pub of: Option<&'static str>,
}

const fn one(name: &'static str, kind: Kind) -> Row {
    row(name, kind, 0)
}

const fn row(name: &'static str, kind: Kind, width: i32) -> Row {
    Row {
        name,
        kind,
        width,
        of: None,
    }
}

const fn of(name: &'static str, kind: Kind, of: &'static str) -> Row {
    Row {
        name,
        kind,
        width: 0,
        of: Some(of),
    }
}

pub(super) const TYPES: &[(&str, &[Row])] = &[
    (
        "Animation",
        &[
            one("Name", Text),
            one("Duration", F32),
            one("TimeStep", F32),
            one("Oversampling", F32),
            of("TrackGroups", References, "TrackGroup"),
            one("DefaultLoopCount", I32),
            one("Flags", I32),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "TrackGroup",
        &[
            one("Name", Text),
            of("VectorTracks", Array, "VectorTrack"),
            of("TransformTracks", Array, "TransformTrack"),
            of("TransformLODErrors", Array, "Real32"),
            of("TextTracks", Array, "TextTrack"),
            one("InitialPlacement", Transform),
            one("AccumulationFlags", I32),
            row("LoopTranslation", F32, 3),
            of("PeriodicLoop", Reference, "PeriodicLoop"),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "VectorTrack",
        &[
            one("Name", Text),
            one("TrackKey", U32),
            one("Dimension", I32),
            of("ValueCurve", Inline, "Curve2"),
        ],
    ),
    ("Curve2", &[one("CurveData", Variant)]),
    (
        "TransformTrack",
        &[
            one("Name", Text),
            one("Flags", I32),
            of("OrientationCurve", Inline, "Curve2"),
            of("PositionCurve", Inline, "Curve2"),
            of("ScaleShearCurve", Inline, "Curve2"),
        ],
    ),
    ("Real32", &[one("Real32", F32)]),
    (
        "TextTrack",
        &[one("Name", Text), of("Entries", Array, "TextTrackEntry")],
    ),
    (
        "TextTrackEntry",
        &[one("TimeStamp", F32), one("Text", Text)],
    ),
    (
        "PeriodicLoop",
        &[
            one("Radius", F32),
            one("dAngle", F32),
            one("dZ", F32),
            row("BasisX", F32, 3),
            row("BasisY", F32, 3),
            row("Axis", F32, 3),
        ],
    ),
    (
        "ArtToolInfo",
        &[
            one("FromArtToolName", Text),
            one("ArtToolMajorRevision", I32),
            one("ArtToolMinorRevision", I32),
            one("ArtToolPointerSize", I32),
            one("UnitsPerMeter", F32),
            row("Origin", F32, 3),
            row("RightVector", F32, 3),
            row("UpVector", F32, 3),
            row("BackVector", F32, 3),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "BoneBinding",
        &[
            one("BoneName", Text),
            row("OBBMin", F32, 3),
            row("OBBMax", F32, 3),
            of("TriangleIndices", Array, "Int32"),
        ],
    ),
    ("Int32", &[one("Int32", I32)]),
    (
        "Bone",
        &[
            one("Name", Text),
            one("ParentIndex", I32),
            one("Transform", Transform),
            row("InverseWorldTransform", F32, 16),
            one("LODError", F32),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "CurveDataD3Constant32f",
        &[
            of("CurveDataHeader_D3Constant32f", Inline, "CurveDataHeader"),
            one("Padding", I16),
            row("Controls", F32, 3),
        ],
    ),
    ("CurveDataHeader", &[one("Format", U8), one("Degree", U8)]),
    (
        "CurveDataD3I1K16uC16u",
        &[
            of("CurveDataHeader_D3I1K16uC16u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            row("ControlScales", F32, 3),
            row("ControlOffsets", F32, 3),
            of("KnotsControls", Array, "UInt16"),
        ],
    ),
    ("UInt16", &[one("UInt16", U16)]),
    (
        "CurveDataD3I1K32fC32f",
        &[
            of("CurveDataHeader_D3I1K32fC32f", Inline, "CurveDataHeader"),
            one("Padding", U16),
            row("ControlScales", F32, 3),
            row("ControlOffsets", F32, 3),
            of("KnotsControls", Array, "Real32"),
        ],
    ),
    (
        "CurveDataD3I1K8uC8u",
        &[
            of("CurveDataHeader_D3I1K8uC8u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            row("ControlScales", F32, 3),
            row("ControlOffsets", F32, 3),
            of("KnotsControls", Array, "UInt8"),
        ],
    ),
    ("UInt8", &[one("UInt8", U8)]),
    (
        "CurveDataD3K16uC16u",
        &[
            of("CurveDataHeader_D3K16uC16u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            row("ControlScales", F32, 3),
            row("ControlOffsets", F32, 3),
            of("KnotsControls", Array, "UInt16"),
        ],
    ),
    (
        "CurveDataD3K8uC8u",
        &[
            of("CurveDataHeader_D3K8uC8u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            row("ControlScales", F32, 3),
            row("ControlOffsets", F32, 3),
            of("KnotsControls", Array, "UInt8"),
        ],
    ),
    (
        "CurveDataD4Constant32f",
        &[
            of("CurveDataHeader_D4Constant32f", Inline, "CurveDataHeader"),
            one("Padding", I16),
            row("Controls", F32, 4),
        ],
    ),
    (
        "CurveDataD4nK16uC15u",
        &[
            of("CurveDataHeader_D4nK16uC15u", Inline, "CurveDataHeader"),
            one("ScaleOffsetTableEntries", U16),
            one("OneOverKnotScale", F32),
            of("KnotsControls", Array, "UInt16"),
        ],
    ),
    (
        "CurveDataD4nK8uC7u",
        &[
            of("CurveDataHeader_D4nK8uC7u", Inline, "CurveDataHeader"),
            one("ScaleOffsetTableEntries", U16),
            one("OneOverKnotScale", F32),
            of("KnotsControls", Array, "UInt8"),
        ],
    ),
    (
        "CurveDataD9I1K16uC16u",
        &[
            of("CurveDataHeader_D9I1K16uC16u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            one("ControlScale", F32),
            one("ControlOffset", F32),
            of("KnotsControls", Array, "UInt16"),
        ],
    ),
    (
        "CurveDataD9I1K8uC8u",
        &[
            of("CurveDataHeader_D9I1K8uC8u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            one("ControlScale", F32),
            one("ControlOffset", F32),
            of("KnotsControls", Array, "UInt8"),
        ],
    ),
    (
        "CurveDataD9I3K16uC16u",
        &[
            of("CurveDataHeader_D9I3K16uC16u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            row("ControlScales", F32, 3),
            row("ControlOffsets", F32, 3),
            of("KnotsControls", Array, "UInt16"),
        ],
    ),
    (
        "CurveDataD9I3K8uC8u",
        &[
            of("CurveDataHeader_D9I3K8uC8u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            row("ControlScales", F32, 3),
            row("ControlOffsets", F32, 3),
            of("KnotsControls", Array, "UInt8"),
        ],
    ),
    (
        "CurveDataDaConstant32f",
        &[
            of("CurveDataHeader_DaConstant32f", Inline, "CurveDataHeader"),
            one("Padding", I16),
            of("Controls", Array, "Real32"),
        ],
    ),
    (
        "CurveDataDaIdentity",
        &[
            of("CurveDataHeader_DaIdentity", Inline, "CurveDataHeader"),
            one("Dimension", I16),
        ],
    ),
    (
        "CurveDataDaK16uC16u",
        &[
            of("CurveDataHeader_DaK16uC16u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            of("ControlScaleOffsets", Array, "Real32"),
            of("KnotsControls", Array, "UInt16"),
        ],
    ),
    (
        "CurveDataDaK32fC32f",
        &[
            of("CurveDataHeader_DaK32fC32f", Inline, "CurveDataHeader"),
            one("Padding", I16),
            of("Knots", Array, "Real32"),
            of("Controls", Array, "Real32"),
        ],
    ),
    (
        "CurveDataDaK8uC8u",
        &[
            of("CurveDataHeader_DaK8uC8u", Inline, "CurveDataHeader"),
            one("OneOverKnotScaleTrunc", U16),
            of("ControlScaleOffsets", Array, "Real32"),
            of("KnotsControls", Array, "UInt8"),
        ],
    ),
    (
        "CurveDataDaKeyframes32f",
        &[
            of("CurveDataHeader_DaKeyframes32f", Inline, "CurveDataHeader"),
            one("Dimension", I16),
            of("Controls", Array, "Real32"),
        ],
    ),
    ("Empty", &[]),
    (
        "ExporterInfo",
        &[
            one("ExporterName", Text),
            one("ExporterMajorRevision", I32),
            one("ExporterMinorRevision", I32),
            one("ExporterCustomization", I32),
            one("ExporterBuildNumber", I32),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "FileInfo",
        &[
            of("ArtToolInfo", Reference, "ArtToolInfo"),
            of("ExporterInfo", Reference, "ExporterInfo"),
            one("FromFileName", Text),
            of("Textures", References, "Texture"),
            of("Materials", References, "Material"),
            of("Skeletons", References, "Skeleton"),
            of("VertexDatas", References, "VertexData"),
            of("TriTopologies", References, "TriTopology"),
            of("Meshes", References, "Mesh"),
            of("Models", References, "Model"),
            of("TrackGroups", References, "TrackGroup"),
            of("Animations", References, "Animation"),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "Texture",
        &[
            one("FromFileName", Text),
            one("TextureType", I32),
            one("Width", I32),
            one("Height", I32),
            one("Encoding", I32),
            one("SubFormat", I32),
            of("Layout", Inline, "PixelLayout"),
            of("Images", Array, "TextureImage"),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "PixelLayout",
        &[
            one("BytesPerPixel", I32),
            row("ShiftForComponent", I32, 4),
            row("BitsForComponent", I32, 4),
        ],
    ),
    ("TextureImage", &[of("MIPLevels", Array, "TextureMIPLevel")]),
    (
        "TextureMIPLevel",
        &[one("Stride", I32), of("PixelBytes", Array, "UInt8")],
    ),
    (
        "Material",
        &[
            one("Name", Text),
            of("Maps", Array, "MaterialMap"),
            of("Texture", Reference, "Texture"),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "MaterialMap",
        &[one("Usage", Text), of("Map", Reference, "Material")],
    ),
    (
        "Skeleton",
        &[
            one("Name", Text),
            of("Bones", Array, "Bone"),
            one("LODType", I32),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "VertexData",
        &[
            one("Vertices", VariantArray),
            of("VertexComponentNames", Array, "String"),
            of("VertexAnnotationSets", Array, "VertexAnnotationSet"),
        ],
    ),
    ("String", &[one("String", Text)]),
    (
        "VertexAnnotationSet",
        &[
            one("Name", Text),
            one("VertexAnnotations", VariantArray),
            one("IndicesMapFromVertexToAnnotation", I32),
            of("VertexAnnotationIndices", Array, "Int32"),
        ],
    ),
    (
        "TriTopology",
        &[
            of("Groups", Array, "TriMaterialGroup"),
            of("Indices", Array, "Int32"),
            of("Indices16", Array, "Int16"),
            of("VertexToVertexMap", Array, "Int32"),
            of("VertexToTriangleMap", Array, "Int32"),
            of("SideToNeighborMap", Array, "Int32"),
            of("PolygonIndexStarts", Array, "Int32"),
            of("PolygonIndices", Array, "Int32"),
            of("BonesForTriangle", Array, "Int32"),
            of("TriangleToBoneIndices", Array, "Int32"),
            of("TriAnnotationSets", Array, "TriAnnotationSet"),
        ],
    ),
    (
        "TriMaterialGroup",
        &[
            one("MaterialIndex", I32),
            one("TriFirst", I32),
            one("TriCount", I32),
        ],
    ),
    ("Int16", &[one("Int16", I16)]),
    (
        "TriAnnotationSet",
        &[
            one("Name", Text),
            one("TriAnnotations", VariantArray),
            one("IndicesMapFromTriToAnnotation", I32),
            of("TriAnnotationIndices", Array, "Int32"),
        ],
    ),
    (
        "Mesh",
        &[
            one("Name", Text),
            of("PrimaryVertexData", Reference, "VertexData"),
            of("MorphTargets", Array, "MorphTarget"),
            of("PrimaryTopology", Reference, "TriTopology"),
            of("MaterialBindings", Array, "MaterialBinding"),
            of("BoneBindings", Array, "BoneBinding"),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "MorphTarget",
        &[
            one("ScalarName", Text),
            of("VertexData", Reference, "VertexData"),
            one("DataIsDeltas", I32),
        ],
    ),
    ("MaterialBinding", &[of("Material", Reference, "Material")]),
    (
        "Model",
        &[
            one("Name", Text),
            of("Skeleton", Reference, "Skeleton"),
            one("InitialPlacement", Transform),
            of("MeshBindings", Array, "ModelMeshBinding"),
            one("ExtendedData", Variant),
        ],
    ),
    ("ModelMeshBinding", &[of("Mesh", Reference, "Mesh")]),
    (
        "GBX333Vertex",
        &[
            row("Tangent", F32, 3),
            row("Binormal", F32, 3),
            row("TangentBinormalCross", F32, 3),
        ],
    ),
    (
        "LocalPoseTransform",
        &[
            one("Weight", F32),
            one("Count", I32),
            one("Transform", Transform),
            one("TraversalID", U32),
        ],
    ),
    (
        "LocalPose",
        &[
            of("Transforms", Array, "LocalPoseTransform"),
            one("FillThreshold", F32),
            one("TraversalID", U32),
            one("NextPose", Empty),
        ],
    ),
    ("Matrix4x4", &[row("Matrix4x4", F32, 16)]),
    ("ModFileInfo", &[]),
    (
        "OldCurve",
        &[
            one("Degree", I32),
            of("Knots", Array, "Real32"),
            of("Controls", Array, "Real32"),
        ],
    ),
    ("Quad", &[row("Real32", F32, 4)]),
    (
        "SPUAnimationInfo",
        &[
            of("SPUAnimations", References, "SPUAnimation"),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "SPUAnimation",
        &[
            one("Name", Text),
            one("Duration", F32),
            one("TimeStep", F32),
            one("Oversampling", F32),
            of("TrackGroups", References, "SPUTrackGroup"),
        ],
    ),
    (
        "SPUTrackGroup",
        &[
            one("Name", Text),
            one("Flags", I32),
            of("TrackNames", Array, "String"),
            of("TransformTracks", Array, "SPUTransformTrack"),
            of("CurveBytes", Array, "UInt8"),
        ],
    ),
    (
        "SPUTransformTrack",
        &[
            one("FromNameIndex", U32),
            one("Flags", U32),
            one("AnimLODValue", F32),
            one("Transform", Transform),
            one("PosCurveOffset", U32),
            one("OriCurveOffset", U32),
            one("SSCurveOffset", U32),
            one("BytesRequiredToSample", U32),
        ],
    ),
    (
        "StringDatabase",
        &[
            of("Strings", Array, "String"),
            one("DatabaseCRC", U32),
            one("ExtendedData", Variant),
        ],
    ),
    (
        "TrackMask",
        &[
            one("DefaultWeight", F32),
            of("BoneWeights", Array, "Real32"),
        ],
    ),
    ("Transform", &[one("Transform", Transform)]),
    ("Triple", &[row("Real32", F32, 3)]),
    ("UInt32", &[one("UInt32", U32)]),
    (
        "UnboundTrackMask",
        &[
            one("DefaultWeight", F32),
            of("Weights", Array, "UnboundTrackMaskWeight"),
        ],
    ),
    (
        "UnboundTrackMaskWeight",
        &[one("Name", Text), one("Weight", F32)],
    ),
    ("Variant", &[one("Variant", Variant)]),
    (
        "VertexWeightArrays",
        &[row("BoneWeights", F32, 256), row("BoneIndices", U32, 256)],
    ),
];
