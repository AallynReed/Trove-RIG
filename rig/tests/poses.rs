//! Skeletons and poses next to the original's.

#![cfg(windows)]

mod common;

use std::collections::HashSet;
use std::ffi::{CString, c_char};
use std::{fs, ptr, slice};

use common::bench::{
    Address, Aligned, BONE, Bench, Check, In, Ints, Out, TheirPose, pointer_at, some_transform,
};
use common::both::numbered;
use common::original::{Original, call};
use common::random;
use trove_rig::convert::convert;
use trove_rig::mask::{Found, NamedMask};
use trove_rig::matrix::{self, Matrix4};
use trove_rig::names::captured;
use trove_rig::pose::Side;
use trove_rig::skeleton::{BoneSet, Lod, chain_up};
use trove_rig::transform::Transform;
use trove_rig::{File, Limits, Mask, Pose, Skeleton, Tree, Types, WorldPose};

impl Bench<'_> {
    fn blending(&mut self, skeleton: &Skeleton, theirs: Address) {
        let (original, count) = (self.original, skeleton.bones.len());
        let (a, other_a) = self.some_pose(skeleton, theirs, None);
        let (b, other_b) = self.some_pose(skeleton, theirs, None);
        let (c, other_c) = self.some_pose(skeleton, theirs, None);
        let out = TheirPose::new(original, count);
        let t = [0.0, 0.0005, 0.9995, 1.0, (self.random)(), (self.random)()][self.pick(6)];

        let mut own = a.clone();
        own.blend(&b, t, None, 0..count);
        call!(original, "GrannyLinearBlend", (out.1 => Address, other_a.1 => Address, other_b.1 => Address, t => f32) -> ());
        self.check.pose("blended", &own, &out);
        let mut own = a.clone();
        own.blend(&b, t, Some(skeleton), 0..count);
        call!(original, "GrannyLinearBlendNeighborhood", (
            out.1 => Address, other_a.1 => Address, other_b.1 => Address, t => f32, theirs => Address
        ) -> ());
        self.check.pose("blended near", &own, &out);
        let first = self.pick(count);
        let some = first..first + self.pick(count - first + 1);
        let mut own = a.clone();
        own.blend(&b, t, None, some.clone());
        out.copy(&other_a);
        call!(original, "GrannyLinearBlendRanged", (
            out.1 => Address, other_a.1 => Address, other_b.1 => Address, first as i32 => i32,
            some.len() as i32 => i32, t => f32
        ) -> ());
        self.check.pose("blended partly", &own, &out);

        let (mask, other_mask) = self.some_mask(count);
        let mut own = a.clone();
        own.add_difference(&b, &c, t, None, some.clone());
        out.copy(&other_a);
        call!(original, "GrannyAdditiveBlend", (
            out.1 => Address, other_b.1 => Address, other_c.1 => Address, first as i32 => i32,
            some.len() as i32 => i32, t => f32
        ) -> ());
        self.check.pose("added", &own, &out);
        let mut own = a.clone();
        own.add_difference(&b, &c, t, Some(&mask), 0..count);
        out.copy(&other_a);
        call!(original, "GrannyMaskedAdditiveBlend", (
            out.1 => Address, other_b.1 => Address, other_c.1 => Address, 0 => i32, count as i32 => i32,
            other_mask => Address, t => f32
        ) -> ());
        self.check.pose("added by a mask", &own, &out);

        let low = [0.0, 1.0, t, (self.random)()][self.pick(4)];
        for (mask, other_mask) in [(None, ptr::null()), (Some(&mask), other_mask)] {
            let mut own = a.clone();
            own.blend_masked(&b, low, t, mask);
            out.copy(&other_a);
            call!(original, "GrannyModulationCompositeLocalPose", (
                out.1 => Address, low => f32, t => f32, other_mask => Address, other_b.1 => Address
            ) -> ());
            self.check.pose("blended by a mask", &own, &out);
        }
        let mut own = a.clone();
        own.scale_weights(t);
        call!(original, "GrannyScaleLocalPoseWeight", (other_a.1 => Address, t => f32) -> ());
        self.check.pose("scaled", &own, &other_a);
        call!(original, "GrannyFreeTrackMask", (other_mask => Address) -> ());
    }

    fn worlds(&mut self, skeleton: &Skeleton, theirs: Address) {
        let (original, count) = (self.original, skeleton.bones.len());
        let whole = count as i32;
        let root = self.some_root();
        let at = root.0.as_ptr();
        let (pose, other) = self.some_pose(skeleton, theirs, None);
        let mut world = WorldPose::new(count);
        world.build(skeleton, &pose, &root.0, 0..count);
        let out = call!(original, "GrannyNewWorldPose", (whole => i32) -> Address);
        let matrices =
            call!(original, "GrannyGetWorldPose4x4Array", (out => Address) -> *const Matrix4);
        call!(original, "GrannyBuildWorldPose", (
            theirs => Address, 0 => i32, whole => i32, other.1 => Address, at => In, out => Address
        ) -> ());
        self.check.matrices("world", &world.bones, matrices);
        let skin: Vec<_> = (0..count).map(|i| world.skin_matrix(skeleton, i)).collect();
        let composites = call!(original, "GrannyGetWorldPoseComposite4x4Array", (out => Address) -> *const Matrix4);
        self.check.matrices("skin", &skin, composites);
        let mut buffer = vec![Aligned([0.0; 16]); count];
        call!(original, "GrannyBuildCompositeBuffer", (
            theirs => Address, 0 => i32, whole => i32, out => Address, buffer.as_mut_ptr() => *mut Aligned
        ) -> ());
        self.check.matrices("skin", &skin, buffer.as_ptr().cast());
        call!(original, "GrannyBuildCompositeBufferTransposed", (
            theirs => Address, 0 => i32, whole => i32, out => Address, buffer.as_mut_ptr() => *mut Aligned
        ) -> ());
        let columns: Vec<_> = skin.iter().flat_map(matrix::columns).collect();
        let flat = unsafe { slice::from_raw_parts(buffer.as_ptr().cast::<f32>(), count * 12) };
        self.check.floats("skin, columns", &columns, flat);
        let some: Vec<_> = (0..count).map(|_| self.pick(count)).collect();
        let indices: Vec<_> = some.iter().map(|&i| i as i32).collect();
        call!(original, "GrannyBuildIndexedCompositeBuffer", (
            theirs => Address, out => Address, indices.as_ptr() => Ints, whole => i32, buffer.as_mut_ptr() => *mut Aligned
        ) -> ());
        let picked: Vec<_> = some.iter().map(|&i| skin[i]).collect();
        self.check.matrices("skin", &picked, buffer.as_ptr().cast());
        call!(original, "GrannyBuildIndexedCompositeBufferTransposed", (
            theirs => Address, out => Address, indices.as_ptr() => Ints, whole => i32, buffer.as_mut_ptr() => *mut Aligned
        ) -> ());
        let columns: Vec<_> = picked.iter().flat_map(matrix::columns).collect();
        let flat = unsafe { slice::from_raw_parts(buffer.as_ptr().cast::<f32>(), count * 12) };
        self.check.floats("skin, columns", &columns, flat);

        // Back to where the bones are seen from their parents.
        let (mut own, back) = (pose.clone(), TheirPose::new(original, count));
        back.copy(&other);
        if own.from_world(skeleton, &world, &root.0, 0..count) {
            call!(original, "GrannyLocalPoseFromWorldPose", (
                theirs => Address, back.1 => Address, out => Address, at => In, 0 => i32, whole => i32
            ) -> ());
            self.check.pose("from the world", &own, &back);
            own.from_rigid_world(skeleton, &world, &root.0, 0..count);
            call!(original, "GrannyLocalPoseFromWorldPoseNoScale", (
                theirs => Address, back.1 => Address, out => Address, at => In, 0 => i32, whole => i32
            ) -> ());
            self.check.pose("from the world, rigid", &own, &back);
        }

        // Another pose for some of the bones.
        let (pose, other) = self.some_pose(skeleton, theirs, None);
        let bone = self.pick(count);
        let chain: Vec<_> = skeleton.upwards(bone, None).collect();
        world.update_chain(skeleton, &pose, &root.0, &chain);
        let joints = [bone as i32, *chain.last().unwrap() as i32];
        let mut full = vec![0i32; count];
        let length = call!(original, "GrannyBuildFullJointChainFromJointChain", (
            theirs => Address, 2 => i32, joints.as_ptr() => Ints, whole => i32, full.as_mut_ptr() => *mut i32
        ) -> i32);
        full.truncate(length as usize);
        let good = full.iter().map(|&i| i as usize).eq(chain.iter().copied());
        self.check
            .that("chain", good, || format!("{chain:?} instead of {full:?}"));
        call!(original, "GrannyUpdateWorldPoseChain", (
            theirs => Address, length - 1 => i32, length => i32, full.as_ptr() => Ints, other.1 => Address, at => In,
            out => Address
        ) -> ());
        self.check
            .matrices("world, one chain", &world.bones, matrices);
        let bone = self.pick(count);
        world.update_below(skeleton, &pose, &root.0, bone);
        call!(original, "GrannyUpdateWorldPoseChildren", (
            theirs => Address, bone as i32 => i32, other.1 => Address, at => In, out => Address
        ) -> ());
        self.check
            .matrices("world, below a bone", &world.bones, matrices);

        for (own_root, at) in [(None, ptr::null()), (Some(&root.0), at)] {
            let mut single = [0.0f32; 16];
            call!(original, "GrannyGetWorldMatrixFromLocalPose", (
                theirs => Address, bone as i32 => i32, other.1 => Address, at => In, single.as_mut_ptr() => Out,
                ptr::null() => Ints, ptr::null() => Ints
            ) -> ());
            self.check.floats(
                "one bone in the world",
                &pose.world_matrix(skeleton, bone, own_root),
                &single,
            );
            if let Some(own) = pose.attachment(skeleton, bone, own_root) {
                call!(original, "GrannyGetAttachmentOffset", (
                    theirs => Address, bone as i32 => i32, other.1 => Address, at => In, single.as_mut_ptr() => Out,
                    ptr::null() => Ints, ptr::null() => Ints
                ) -> ());
                self.check.floats("attachment", &own, &single);
            }
        }
        let needed = self.pick(count + 1);
        world.build_lod(skeleton, &pose, &root.0, 0..count, needed);
        call!(original, "GrannyBuildWorldPoseLOD", (
            theirs => Address, 0 => i32, whole => i32, 0 => i32, needed as i32 => i32, other.1 => Address, at => In,
            out => Address
        ) -> ());
        self.check
            .matrices("world, some at rest", &world.bones, matrices);
        world.rest(skeleton, &root.0, 0..count);
        call!(original, "GrannyBuildRestWorldPose", (
            theirs => Address, 0 => i32, whole => i32, at => In, out => Address
        ) -> ());
        self.check.matrices("world at rest", &world.bones, matrices);
        self.sets(skeleton, theirs, &root, out, matrices);
        call!(original, "GrannyFreeWorldPose", (out => Address) -> ());
    }

    fn sets(
        &mut self,
        skeleton: &Skeleton,
        theirs: Address,
        root: &Aligned,
        out: Address,
        matrices: *const Matrix4,
    ) {
        let (original, count) = (self.original, skeleton.bones.len());
        let whole = count as i32;
        let mut set = BoneSet::new(count);
        let (mut list, mut places) = (vec![-1i32; count + 1], vec![-1i32; count]);
        let bone = self.pick(count);
        set.add(skeleton, bone);
        let mut size = call!(original, "GrannySparseBoneArrayCreateSingleBone", (
            theirs => Address, bone as i32 => i32, list.as_mut_ptr() => *mut i32, places.as_mut_ptr() => *mut i32
        ) -> i32);
        for _ in 0..self.pick(5) {
            let bone = self.pick(count);
            set.add(skeleton, bone);
            size = call!(original, "GrannySparseBoneArrayAddBone", (
                theirs => Address, bone as i32 => i32, size => i32, list.as_mut_ptr() => *mut i32,
                places.as_mut_ptr() => *mut i32
            ) -> i32);
        }
        let own: Vec<_> = set.bones().iter().map(|&i| i as i32).collect();
        let own_places = (0..count).map(|i| set.place(i).map_or(-1, |place| place as i32));
        let good = own == list[..size as usize] && own_places.eq(places.iter().copied());
        self.check.that("sets of bones", good, || {
            format!("{own:?} instead of {list:?}")
        });
        if !good {
            return;
        }
        let (mut pose, other) = (Pose::new(own.len()), TheirPose::new(original, own.len()));
        pose.begin();
        call!(original, "GrannyBeginLocalPoseAccumulation", (
            other.1 => Address, 0 => i32, size => i32, list.as_ptr() => Ints
        ) -> ());
        for (i, &bone) in set.bones().iter().enumerate() {
            let new = some_transform(&mut self.random);
            let weight = (self.random)();
            pose.add(i, weight, Side::Rest, &skeleton.bones[bone].local, &new);
            call!(original, "GrannyAccumulateLocalTransform", (
                other.1 => Address, i as i32 => i32, bone as i32 => i32, weight => f32, theirs => Address,
                Side::Rest as i32 => i32, &new => *const Transform
            ) -> ());
        }
        pose.finish_set(skeleton, &set);
        call!(original, "GrannyEndLocalPoseAccumulation", (
            other.1 => Address, 0 => i32, size => i32, theirs => Address, list.as_ptr() => Ints
        ) -> ());
        self.check.pose("pose of a set", &pose, &other);
        let (mut wide, other_wide) = self.some_pose(skeleton, theirs, None);
        pose.expand(skeleton, &set, &mut wide);
        call!(original, "GrannySparseBoneArrayExpand", (
            theirs => Address, other.1 => Address, size => i32, list.as_ptr() => Ints, places.as_ptr() => Ints,
            whole => i32, other_wide.1 => Address
        ) -> ());
        self.check.pose("expanded", &wide, &other_wide);
        let mut world = WorldPose::new(count);
        world.build_set(skeleton, &pose, &set, &root.0, 0..count);
        call!(original, "GrannyBuildWorldPoseSparse", (
            theirs => Address, 0 => i32, whole => i32, list.as_ptr() => Ints, places.as_ptr() => Ints,
            other.1 => Address, root.0.as_ptr() => In, out => Address
        ) -> ());
        self.check
            .matrices("world of a set", &world.bones, matrices);
        let bone = own[self.pick(own.len())];
        let mut single = [0.0f32; 16];
        call!(original, "GrannyGetWorldMatrixFromLocalPose", (
            theirs => Address, bone => i32, other.1 => Address, root.0.as_ptr() => In, single.as_mut_ptr() => Out,
            list.as_ptr() => Ints, places.as_ptr() => Ints
        ) -> ());
        let own = pose.world_matrix_set(skeleton, bone as usize, Some(&root.0), &set);
        self.check.floats("one bone of a set", &own, &single);
        let (mask, other_mask) = self.some_mask(count);
        let more = pose.clone();
        let mut own = pose.clone();
        own.scale_weights(0.5);
        let copy = TheirPose::new(original, more.len());
        copy.copy(&other);
        call!(original, "GrannyScaleLocalPoseWeight", (copy.1 => Address, 0.5 => f32) -> ());
        own.blend_masked_set(&more, 0.1, 0.9, Some(&mask), &set);
        call!(original, "GrannyModulationCompositeLocalPoseSparse", (
            copy.1 => Address, 0.1 => f32, 0.9 => f32, other_mask => Address, other.1 => Address, list.as_ptr() => Ints
        ) -> ());
        self.check.pose("set blended by a mask", &own, &copy);
        call!(original, "GrannyFreeTrackMask", (other_mask => Address) -> ());
    }

    fn masks(&mut self, skeleton: &Skeleton, theirs: Address) {
        let (original, count) = (self.original, skeleton.bones.len());
        let (mut own, other) = self.some_mask(count);
        self.mask("mask", &own, other);
        let (bone, weight) = (self.pick(count), (self.random)());
        own.set_upwards(skeleton, bone, weight);
        call!(original, "GrannySetSkeletonTrackMaskChainUpwards", (
            other => Address, theirs => Address, bone as i32 => i32, weight => f32
        ) -> ());
        self.mask("mask upwards", &own, other);
        let (bone, weight) = (self.pick(count), (self.random)());
        own.set_downwards(skeleton, bone, weight);
        call!(original, "GrannySetSkeletonTrackMaskChainDownwards", (
            other => Address, theirs => Address, bone as i32 => i32, weight => f32
        ) -> ());
        self.mask("mask downwards", &own, other);
        own.invert();
        call!(original, "GrannyInvertTrackMask", (other => Address) -> ());
        self.mask("mask inverted", &own, other);

        // By name.
        let names = 1 + self.pick(4);
        let mut named = NamedMask {
            default: (self.random)(),
            weights: Vec::new(),
        };
        let unbound = call!(original, "GrannyNewUnboundTrackMask", (named.default => f32, names as i32 => i32) -> Address);
        let list = pointer_at(unbound, 8).cast_mut();
        let mut texts = Vec::new();
        for i in 0..names {
            let name = skeleton.bones[self.pick(count)].name.clone();
            let weight = (self.random)();
            let text = CString::new(name.as_str()).unwrap();
            unsafe {
                list.add(i * 12)
                    .cast::<Address>()
                    .write_unaligned(text.as_ptr().cast());
                list.add(i * 12 + 8).cast::<f32>().write_unaligned(weight);
            }
            texts.push(text);
            named.weights.push((name, weight));
        }
        let model = [
            ptr::null(),
            theirs,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
        ];
        call!(original, "GrannyBindTrackmaskToModel", (
            unbound => Address, model.as_ptr() => *const Address, other => Address
        ) -> ());
        let own = named.bind(skeleton.bones.iter().map(|bone| bone.name.as_str()));
        self.mask("mask by name", &own, other);
        for text in &texts {
            let place = call!(original, "GrannyFindMaskIndexForName", (unbound => Address, text.as_ptr() => *const c_char) -> i32);
            let place = named.weights[place as usize].1;
            self.check.floats(
                "name in a mask",
                &[named.get(text.to_str().unwrap())],
                &[place],
            );
        }
        call!(original, "GrannyFreeUnboundTrackMask", (unbound => Address) -> ());
        call!(original, "GrannyFreeTrackMask", (other => Address) -> ());
    }

    fn bones(&mut self, skeleton: &Skeleton, theirs: Address) {
        let original = self.original;
        for bone in &skeleton.bones {
            let name = CString::new(bone.name.as_str()).unwrap();
            let loud = CString::new(bone.name.to_uppercase()).unwrap();
            let mut at = 0i32;
            assert!(
                call!(original, "GrannyFindBoneByName", (theirs => Address, name.as_ptr() => *const c_char, &mut at => *mut i32) -> bool)
            );
            let own = skeleton.bone_named(&bone.name);
            self.check
                .that("bone by name", own == Some(at as usize), || {
                    format!("{own:?}, {at}")
                });
            let found = call!(original, "GrannyFindBoneByNameLowercase", (theirs => Address, loud.as_ptr() => *const c_char, &mut at => *mut i32) -> bool);
            let own = skeleton.bone_named_like(&bone.name.to_uppercase());
            self.check.that(
                "bone by name, any case",
                own == found.then_some(at as usize),
                || format!("{own:?}, {at}"),
            );
            // A pattern from the name: the middle or the last letter is open.
            let letters = bone.name.len();
            if letters < 3 || !bone.name.is_ascii() {
                continue;
            }
            let cut = 1 + self.pick(letters - 2);
            for (wild, pattern) in [
                (&bone.name[cut..], format!("{}*", &bone.name[..cut])),
                (&bone.name[..cut], format!("*{}", &bone.name[cut..])),
                (
                    &bone.name[cut..=cut],
                    format!("{}?{}", &bone.name[..cut], &bone.name[cut + 1..]),
                ),
            ] {
                let (text, rule) = (
                    CString::new(wild).unwrap(),
                    CString::new(pattern.as_str()).unwrap(),
                );
                let found = call!(original, "GrannyFindBoneByRule", (
                    theirs => Address, text.as_ptr() => *const c_char, rule.as_ptr() => *const c_char, &mut at => *mut i32
                ) -> bool);
                // The original also takes bones that don't fit the pattern, if what it captured up to there is right.
                let fits =
                    |at: i32| captured(&skeleton.bones[at as usize].name, Some(&pattern)).is_some();
                if found && !fits(at) {
                    continue;
                }
                let own = skeleton.bone_by_pattern(wild, Some(&pattern));
                self.check.that(
                    "bone by pattern",
                    own == found.then_some(at as usize),
                    || format!("{wild} in {pattern} is {own:?}, not {at}"),
                );
            }
        }
        // Seen from the model.
        let mut own: Vec<_> = skeleton.bones.iter().map(|bone| bone.local).collect();
        chain_up(&mut own, |i| skeleton.bones[i].parent);
        let mut out = vec![Transform::ZERO; own.len()];
        let list = pointer_at(theirs, 12);
        call!(original, "GrannyBuildSkeletonRelativeTransforms", (
            BONE as i32 => i32, list.wrapping_add(12) => Address, BONE as i32 => i32, list.wrapping_add(8) => Address,
            own.len() as i32 => i32, size_of::<Transform>() as i32 => i32, out.as_mut_ptr() => *mut Transform
        ) -> ());
        for (own, other) in own.iter().zip(&out) {
            let place = |t: &Transform| [&t.position[..], &t.orientation, &t.scale_shear].concat();
            self.check
                .floats("bones in the model", &place(own), &place(other));
        }
    }

    /// Changes the errors of both skeletons and lets some bones go.
    fn details(&mut self, skeleton: &mut Skeleton, theirs: Address) {
        let original = self.original;
        let fading = call!(original, "GrannyGetGlobalLODFadingFactor", () -> f32);
        self.check
            .floats("fading", &[Lod::default().fading], &[fading]);
        let list = pointer_at(theirs, 12).cast_mut();
        let mut error = 10.0;
        for (i, bone) in skeleton.bones.iter_mut().enumerate() {
            error *= 1.0 - (self.random)() * 0.2;
            bone.lod_error = error;
            unsafe {
                list.add(i * BONE + 144)
                    .cast::<f32>()
                    .write_unaligned(error)
            };
        }
        skeleton.lod_type = 1;
        unsafe { theirs.cast_mut().add(20).cast::<i32>().write_unaligned(1) };
        for _ in 0..4 {
            let lod = Lod {
                error: (self.random)() * 12.0,
                ..Lod::default()
            };
            let needed = call!(original, "GrannyGetBoneCountForLOD", (theirs => Address, lod.error => f32) -> i32);
            let own = skeleton.bones_needed(&lod);
            self.check.that("bones needed", own == needed as usize, || {
                format!("{own}, not {needed}")
            });
            let needed = [skeleton.bones.len(), own][self.pick(2)];
            self.some_pose(skeleton, theirs, Some((needed, lod)));
        }
    }
}

#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn poses_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let target = original.exported_type("GrannyFileInfoType");
    let mut bench = Bench {
        original: &original,
        check: Check::default(),
        random: Box::new(random(5)),
    };
    let mut seen = HashSet::new();
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if path.extension().unwrap() != "gr2" || numbered(&tree) {
            continue;
        }
        let ours = convert(&tree, &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let list = ours.root().unwrap().list("Skeletons").unwrap();
        if list.is_empty() {
            continue;
        }
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        let (_, at) = types.find(info, "Skeletons", 8).unwrap();
        let skeletons = pointer_at(theirs.object, at + 4);
        for (i, object) in list.iter().enumerate() {
            let object = object.unwrap();
            bench.check.place = format!("{}, skeleton {i}", path.display());
            let mut skeleton = Skeleton::read(&object).unwrap();
            let theirs = pointer_at(skeletons, i * 8);
            // Many files bring the same skeleton.
            let new = seen.insert(format!("{skeleton:?}"));
            if skeleton.bones.is_empty() || !new {
                continue;
            }
            let count = skeleton.bones.len();
            for name in [
                "Weight",
                "Mask",
                "GrannyMaskWeight",
                "mask_upper",
                "UDPUserPropBuffer",
            ] {
                let inherit = bench.pick(2) == 1;
                let Ok((own, found)) = Mask::read(&object, name, 0.25, inherit) else {
                    continue;
                };
                let text = CString::new(name).unwrap();
                let mask = call!(&original, "GrannyNewTrackMask", (0.5 => f32, count as i32 => i32) -> Address);
                let result = call!(&original, "GrannyExtractTrackMask", (
                    mask => Address, count as i32 => i32, theirs => Address, text.as_ptr() => *const c_char,
                    0.25 => f32, inherit => bool
                ) -> i32);
                let own_result = [Found::All, Found::Some, Found::None][result as usize];
                bench
                    .check
                    .that("weights in the file", own_result == found, || {
                        format!("{found:?}, not {own_result:?}")
                    });
                bench.mask("weights in the file", &own, mask);
                call!(&original, "GrannyFreeTrackMask", (mask => Address) -> ());
            }
            bench.bones(&skeleton, theirs);
            for _ in 0..3 {
                bench.masks(&skeleton, theirs);
                bench.blending(&skeleton, theirs);
                bench.worlds(&skeleton, theirs);
            }
            bench.details(&mut skeleton, theirs);
        }
        original.free(theirs.object);
    }
    println!("{} skeletons", seen.len());
    bench.check.finish();
}
