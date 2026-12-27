//! What the parts of a graph hold. The names in quotes are those in the file.

use super::value::{choices, kinds, parts};
use super::{ConditionId, NodeId, TransitionId};
use crate::mask::NamedMask;

choices! {
    pub enum EdgeKind { Pose = 0, Number = 1, Mask = 2, Events = 3, Morph = 4 }

    pub enum GraphAxis { X = 0, Y = 1, Z = 2, NegativeX = 3, NegativeY = 4, NegativeZ = 5 }

    pub enum Remap {
        /// An input takes the output of the next smaller one in the list.
        Steps = 0,
        /// Like `Steps`, for inputs that should all be in the list.
        Exact = 1,
        WholeNumbers = 2,
        Smooth = 3,
        /// Inputs that aren't in the list take the fallback.
        WithFallback = 4,
    }

    pub enum TargetKind {
        /// A bone of this skeleton, where it was put away.
        Bone = 0,
        /// Any other matrix that was put away by name.
        Name = 1,
        User = 2,
    }

    pub enum OffsetKind { Target = 0, Effector = 1 }

    pub enum ParameterKind { Value = 0, Random = 1, Timer = 2 }

    pub enum Compared { Less = 0, More = 1, AtMost = 2, AtLeast = 3, Equal = 4, NotEqual = 5 }

    pub enum BlendShape { Linear = 0, Smooth = 1 }

    /// Whose events a running transition passes on.
    pub enum EventRule { Nearest = 0, Both = 1, Start = 2, End = 3, Neither = 4 }
}

parts! {
    NodeCommon {
        name: Option<String> = "Name",
        /// The name was not chosen by anybody.
        unnamed: bool = "NameIsDefault",
        /// Where the editor shows it.
        x: f32 = "EditingPosX",
        y: f32 = "EditingPosY",
        inputs: Vec<Edge> = "InputEdges",
        outputs: Vec<Edge> = "OutputEdges",
        /// Those that leave this state, in the order they are tried.
        transitions: Vec<Option<TransitionId>> = "Transitions",
        parent: Option<NodeId> = "ParentToken",
        /// `key=value;` over and over.
        notes: Option<String> = "UserKeyValues",
        any_transition: Option<TransitionId> = "AnyTransition",
    }

    Edge {
        name: Option<String> = "EdgeName",
        kind: EdgeKind = "EdgeType",
        /// Only seen from inside its container.
        internal: bool = "IsInternal",
        /// The edge on the other side of the container that goes on from here.
        forward: Option<usize> = "ForwardEdge",
        from: Option<NodeId> = "OtherNode",
        output: Option<usize> = "OtherNodeEdge",
    }

    Container {
        children: Vec<Option<NodeId>> = "ChildTokens",
        x: i32 = "EditingPosX",
        y: i32 = "EditingPosY",
        comments: Vec<Comment> = "Comments",
    }

    Comment {
        text: Option<String> = "Text",
        x: i32 = "PosX",
        y: i32 = "PosY",
        width: i32 = "SizeX",
        height: i32 = "SizeY",
    }

    TransitionCommon {
        name: Option<String> = "Name",
        start: Option<NodeId> = "StartNode",
        start_x: f32 = "StartX",
        start_y: f32 = "StartY",
        end: Option<NodeId> = "EndNode",
        end_x: f32 = "EndX",
        end_y: f32 = "EndY",
        duration: f32 = "Duration",
        /// All conditions have to hold, not only one.
        all: bool = "AndConditions",
        conditions: Vec<Option<ConditionId>> = "Conditionals",
        /// Which conditions must not hold.
        inverted: Vec<u8> = "InvertConditionals",
        syncs: Vec<Sync> = "Syncs",
        /// Is tried before the others when this one is over.
        preferred_exit: Option<TransitionId> = "PreferredExit",
        events: EventRule = "EventHandlingScheme",
        notes: Option<String> = "UserKeyValues",
        /// Can take over while the transition to its start still runs.
        interrupts: bool = "AllowTransitionExit",
        /// The state in the end to begin with, if that is a state machine.
        end_start: Option<NodeId> = "DestinationStartNode",
        from_any: bool = "IsAnyTransition",
        shape: BlendShape = "BlendType",
    }

    /// Two nodes that go in step from one event to the next.
    Sync {
        reference: Option<NodeId> = "ReferenceNode",
        synced: Option<NodeId> = "SyncedNode",
        reference_edge: i16 = "ReferenceEventEdge",
        synced_edge: i16 = "SyncedEventEdge",
        event: Option<String> = "EventName",
    }

    ConditionCommon {
        name: Option<String> = "Name",
        /// What it is until it is looked at.
        at_start: bool = "InitialState",
        owner: Option<NodeId> = "Owner",
    }

    AimAtIk {
        target: [f32; 3] = "DefaultAimPosition",
        joint: Option<String> = "DefaultAimJoint",
        head: Option<String> = "HeadName",
        first: Option<String> = "FirstActiveName",
        last: Option<String> = "LastActiveName",
        aim: GraphAxis = "AimAxis",
        ear: GraphAxis = "EarAxis",
        ground: GraphAxis = "GroundNormal",
    }

    AnimSource {
        /// The number of a slot of the graph.
        slot: Option<Slot> = "AnimationSlot",
        /// Plays once.
        once: bool = "ClampedLooping",
        speed: f32 = "Speed",
        /// One entry for each output after the pose, here and in the next two.
        events: Vec<EventTrack> = "EventEdges",
        numbers: Vec<NumberTrack> = "ScalarEdges",
        morphs: Vec<MorphTrack> = "MorphEdges",
        any_transition: bool = "AllowAnyTransition",
        transition_exit: bool = "AllowTransitionExit",
        any_duration: f32 = "AnyTransitionDuration",
    }

    EventTrack {
        /// The start and the loops of the animation are events too.
        loops: bool = "UseAnimEvents",
        name: Option<String> = "TrackName",
    }

    NumberTrack {
        name: Option<String> = "TrackName",
        key: u32 = "TrackKey",
    }

    MorphTrack {
        mesh: Option<String> = "MeshName",
    }

    Blend {
        locked: bool = "PhaseLocked",
        neighbors: bool = "UseNeighborhood",
        choose_once: bool = "ChooseOnActivate",
        map: Vec<i32> = "InputMap",
        poses: i32 = "NumPoseInputs",
        circular: bool = "CircularBlend",
    }

    BlendGraph {
        dummy: Dummy = "DummyMember",
        any_transition: bool = "AllowAnyTransition",
        transition_exit: bool = "AllowTransitionExit",
        any_duration: f32 = "AnyTransitionDuration",
    }

    BlendSelection {
        duration: f32 = "BlendDuration",
    }

    ClampValue {
        low: f32 = "MinValue",
        high: f32 = "MaxValue",
    }

    ConstantVelocity {
        axis: [f32; 3] = "Axis",
        speed: f32 = "Speed",
    }

    CustomRemap {
        points: Vec<Point> = "RemapPoints",
        sorted: Vec<Point> = "SortedRemapPoints",
        kind: Remap = "RemapType",
        low: f32 = "Min",
        high: f32 = "Max",
        fallback: f32 = "Fallback",
    }

    Point {
        x: f32 = "x",
        y: f32 = "y",
    }

    EventRenamer {
        /// Old and new names in turn.
        renames: Vec<Option<String>> = "Renames",
    }

    EventSource {
        events: Vec<Option<String>> = "PossibleEvents",
        global: bool = "Global",
    }

    LinearEquation {
        factor: f32 = "AValue",
        offset: f32 = "BValue",
    }

    LinearRemap {
        points: Vec<SmallPoint> = "RemapPoints",
    }

    /// From 0 to 65535.
    SmallPoint {
        x: u16 = "x",
        y: u16 = "y",
    }

    LodProtect {
        axis: [f32; 3] = "Axis",
        speed: f32 = "Speed",
    }

    MaskSource {
        mask: NamedMask = "Mask",
    }

    MaskedCombine {
        dummy: Dummy = "Dummy",
        /// There is another input for how much of it.
        amount: bool = "HasAmountInput",
    }

    MirrorNode {
        axis: i32 = "MirrorAxis",
        /// Pairs of parts of names, such as those for left and right.
        swaps: Vec<Option<String>> = "NameSwaps",
    }

    OrientMatch {
        target: TargetKind = "TargetType",
        offset: [f32; 3] = "OrientationOffset",
        bone: Option<String> = "OrientBone",
        target_bone: Option<String> = "TargetBone",
    }

    OrientTowards {
        target: [f32; 3] = "DefaultAimPosition",
        bones: Vec<Option<String>> = "BoneSlots",
        aim: GraphAxis = "AimAxis",
    }

    Parameters {
        list: Vec<Parameter> = "Parameters",
        whole: bool = "ClampToInts",
        global: bool = "Global",
    }

    Parameter {
        low: f32 = "MinValue",
        random_low: f32 = "MinRandomValue",
        high: f32 = "MaxValue",
        default: f32 = "DefaultValue",
        max_speed: f32 = "MaxSpeed",
        acceleration: f32 = "Accel",
        random: bool = "Random",
        kind: ParameterKind = "Type",
        delta: i32 = "DeltaParameterIndex",
        whole: bool = "ClampToInts",
        cyclic: bool = "Cyclic",
        unbounded: bool = "Unbounded",
    }

    PoseStorage {
        pose: Option<StoredPose> = "Pose",
        once_per_step: bool = "SampleOncePerFrame",
    }

    PositionIk {
        target: TargetKind = "TargetType",
        matrix: [f32; 16] = "TargetMat4x4",
        offset: [f32; 3] = "Offset",
        offset_kind: OffsetKind = "OffsetType",
        /// How far the sliders in the editor go.
        position_range: f32 = "PositionSliderRange",
        offset_range: f32 = "OffsetSliderRange",
        joint: Option<String> = "TargetJoint",
        end: Option<String> = "EndEffector",
        active: Vec<Joint> = "ActiveJoints",
        rounds: i32 = "Iterations",
        approach: bool = "IterateTargetPosition",
    }

    Joint {
        name: Option<String> = "JointName",
    }

    Selection {
        dummy: Dummy = "DummyMember",
        map: Vec<i32> = "InputMap",
        poses: i32 = "NumPoseInputs",
        choose_once: bool = "ChooseOnActivate",
    }

    StateMachine {
        /// The number of a child.
        start: Option<usize> = "StartState",
        use_last: bool = "UseLastActive",
        random_start: bool = "RandomStartState",
        /// For each child, which of its outputs stands for each of the machine's.
        outputs: Vec<OutputMap> = "OutputMaps",
        conditions: Vec<Option<ConditionId>> = "Conditionals",
        any_transition: bool = "AllowAnyTransition",
        transition_exit: bool = "AllowTransitionExit",
        always_events: bool = "AlwaysUseAnimEvents",
        forward_requests: bool = "AutoForwardTransitionRequests",
        any_duration: f32 = "AnyTransitionDuration",
        /// Takes over when a running transition is interrupted.
        dynamic: Option<TransitionId> = "DynamicTransition",
        morph_meshes: Vec<Option<String>> = "MorphMeshNames",
        retarget_sources: bool = "RetargetAnimationSources",
    }

    OutputMap {
        entries: Vec<i32> = "Entries",
    }

    TimeClamp {
        relative: bool = "RangeIsRelative",
    }

    TimeSelect {
        relative: bool = "TimeIsUnitRelative",
    }

    TimeShift {
        relative: bool = "OffsetIsRelative",
    }

    TwoBoneIk {
        target: [f32; 3] = "DefaultFootPosition",
        foot: Option<String> = "FootName",
        knee: Option<String> = "KneeName",
        hip: Option<String> = "HipName",
        plane: GraphAxis = "KneePlane",
    }

    EventTriggered {
        node: Option<NodeId> = "OutputNodeToken",
        output: Option<usize> = "OutputIndex",
        event: Option<String> = "EventName",
        disabled: bool = "Disabled",
    }

    ScalarCompare {
        list: Vec<Compare> = "Compares",
        all: bool = "AndConditional",
    }

    Compare {
        node: Option<NodeId> = "OutputNodeToken",
        output: Option<usize> = "OutputIdx",
        how: Compared = "Operation",
        value: f32 = "ReferenceValue",
    }

    /// Takes over the condition of a state machine further up.
    ParentCondition {
        levels: i32 = "LevelsUp",
        condition: Option<usize> = "ConditionIndex",
        machine: Option<NodeId> = "ExternalStateMachine",
    }

    NodeStateCondition {
        node: Option<NodeId> = "Node",
        starting: bool = "TransitioningTo",
        active: bool = "Active",
        ending: bool = "TransitioningFrom",
    }

    LastResort {
        ahead: f32 = "LookAhead",
    }

    OnLoop {
        chance: f32 = "Probability",
        ahead: f32 = "LookAhead",
    }

    OnSubLoop {
        node: Option<NodeId> = "Subnode",
        output: Option<usize> = "SubnodeOutput",
        chance_not: f32 = "ProbabilityNotTaken",
        ahead: f32 = "LookAhead",
    }

    /// For kinds that hold nothing.
    Nothing {
        dummy: Dummy = "Dummy",
    }

    /// The same, where the file calls it something else.
    NothingToo {
        dummy: Dummy = "DummyMember",
    }

    NothingYet {
        dummy: Dummy = "Placeholder",
    }
}

/// The number of an animation slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot(pub usize);

/// Room in the file that holds nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dummy;

/// A pose kept in the file: how much each bone was filled, how many poses went into it, and its transform.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredPose {
    pub bones: Vec<StoredBone>,
    pub threshold: f32,
}

impl StoredPose {
    pub fn pose(&self) -> crate::pose::Pose {
        let mut pose = crate::pose::Pose::new(self.bones.len());
        pose.least_weight = self.threshold;
        for (bone, stored) in pose.bones_mut().iter_mut().zip(&self.bones) {
            (bone.weight, bone.local) = (stored.weight, stored.transform);
        }
        pose
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredBone {
    pub weight: f32,
    pub count: i32,
    pub transform: crate::transform::Transform,
}

kinds! {
    pub enum NodeKind {
        AdditiveBlend(NothingToo) = "additive_blend",
        AimAtIk(AimAtIk) = "aimat_ik",
        AnimSource(AnimSource) = "anim_source",
        Blend(Blend) = "blend",
        BlendGraph(BlendGraph) = "blend_graph",
        /// Only in files that are newer than the SDK, as is `EventSelection`.
        BlendSelection(BlendSelection) = "blend_selection",
        ClampValue(ClampValue) = "clamp_value",
        ConstantVelocity(ConstantVelocity) = "constant_velocity",
        CustomRemap(CustomRemap) = "custom_remap",
        EventMixer(NothingToo) = "event_mixer",
        EventRenamer(EventRenamer) = "event_renamer",
        EventSelection(NothingToo) = "event_selection",
        EventSource(EventSource) = "event_source",
        LinearEquation(LinearEquation) = "linear_equation",
        LinearRemap(LinearRemap) = "linear_remap",
        LodProtect(LodProtect) = "lod_protect",
        MaskInvert(Nothing) = "mask_invert",
        MaskSource(MaskSource) = "mask_source",
        MaskUnion(Nothing) = "mask_union",
        MaskedCombine(MaskedCombine) = "masked_combine",
        Mirror(MirrorNode) = "mirror",
        NwayBlend(NothingToo) = "nway_blend",
        OrientMatch(OrientMatch) = "orient_match",
        OrientTowards(OrientTowards) = "orient_towards",
        Parameters(Parameters) = "parameters",
        PoseStorage(PoseStorage) = "pose_storage",
        PositionIk(PositionIk) = "position_ik",
        RestPose(Nothing) = "rest_pose",
        Selection(Selection) = "selection",
        StateMachine(StateMachine) = "state_machine",
        TimeClamp(TimeClamp) = "timeclamp",
        TimeSelect(TimeSelect) = "timeselect",
        TimeShift(TimeShift) = "timeshift",
        TwoBoneIk(TwoBoneIk) = "twobone_ik",
    }

    pub enum TransitionKind {
        /// Takes over when another one is interrupted.
        Dynamic(NothingYet) = "tr_dynamic",
        /// When the start loops and nothing else fired.
        LastResort(LastResort) = "tr_lastresort",
        OnCondition(NothingYet) = "tr_onconditional",
        OnLoop(OnLoop) = "tr_onloop",
        OnRequest(NothingYet) = "tr_onrequest",
        /// When a node somewhere inside the start loops.
        OnSubLoop(OnSubLoop) = "tr_onsubloop",
    }

    pub enum ConditionKind {
        Event(EventTriggered) = "event_triggered",
        NodeState(NodeStateCondition) = "nodestate_condition",
        Parent(ParentCondition) = "parent_condition",
        Numbers(ScalarCompare) = "scalar_compare",
    }
}

impl NodeKind {
    pub fn is_container(&self) -> bool {
        matches!(self, Self::StateMachine(_) | Self::BlendGraph(_))
    }
}
