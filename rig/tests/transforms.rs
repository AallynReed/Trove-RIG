//! Transforms and matrices next to the original's.

#![cfg(windows)]

mod common;

use std::collections::BTreeMap;

use common::original::{Original, call};
use common::random;
use trove_rig::matrix::{self, IDENTITY3, Matrix3, Matrix4};
use trove_rig::quaternion::{self, Quaternion};
use trove_rig::transform::{ORIENTATION, POSITION, SCALE_SHEAR, Similarity, Transform};

type In = *const f32;
type Out = *mut f32;

fn words(transform: &Transform) -> [f32; 17] {
    let mut words = [transform.parts as f32; 17];
    words[1..4].copy_from_slice(&transform.position);
    words[4..8].copy_from_slice(&transform.orientation);
    words[8..].copy_from_slice(&transform.scale_shear);
    words
}

#[derive(Default)]
struct Check(BTreeMap<&'static str, [usize; 2]>);

impl Check {
    fn floats(&mut self, what: &'static str, ours: &[f32], theirs: &[f32]) {
        let same = |(a, b): (&f32, &f32)| {
            (a + 0.0).to_bits() == (b + 0.0).to_bits() || a.is_nan() && b.is_nan()
        };
        assert_eq!(ours.len(), theirs.len());
        let good = ours.iter().zip(theirs).all(same);
        let counts = self.0.entry(what).or_default();
        counts[usize::from(!good)] += 1;
        if !good && counts[1] == 1 {
            println!("{what}: {ours:?} instead of {theirs:?}");
        }
    }

    fn transform(&mut self, what: &'static str, ours: &Transform, theirs: &Transform) {
        self.floats(what, &words(ours), &words(theirs));
    }
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn calculates_like_the_original() {
    let original = &Original::load();
    let mut random = random(11);
    let mut check = Check::default();
    for round in 0..200_000 {
        let size = 10f32.powf(random() * 4.0 - 2.0);
        let mut row =
            |scale: f32| -> [f32; 16] { std::array::from_fn(|_| (random() * 2.0 - 1.0) * scale) };
        let three = |r: [f32; 16]| -> [f32; 3] { std::array::from_fn(|i| r[i]) };
        let nine = |r: [f32; 16]| -> Matrix3 { std::array::from_fn(|i| r[i]) };
        let turn = |r: [f32; 16]| -> Quaternion {
            let q = [r[0], r[1], r[2], r[3]];
            let length = quaternion::dot(&q, &q).sqrt();
            q.map(|v| v / length)
        };
        let mut transform = |parts: usize| {
            let mut new = Transform::IDENTITY;
            new.parts = parts as u32;
            if new.has(POSITION) {
                new.position = three(row(size));
            }
            if new.has(ORIENTATION) {
                new.orientation = turn(row(1.0));
            }
            if new.has(SCALE_SHEAR) {
                let near = nine(row(1.5));
                new.scale_shear = std::array::from_fn(|i| IDENTITY3[i] + near[i]);
            }
            new
        };
        let (a, b) = (transform(round % 8), transform(round / 8 % 8));
        let (v, m, n) = (three(row(size)), row(size), row(1.0));
        let (three_a, three_b) = (nine(row(size)), nine(row(1.0)));
        let near = turn(row(1.0));
        let t = (row(1.0)[0] + 1.0) * 0.5;

        let mut theirs = Transform::IDENTITY;
        let out = &mut theirs as *mut Transform;
        type T = *const Transform;
        type U = *mut Transform;
        let ptr = |v: &[f32]| v.as_ptr();
        call!(original, "GrannyMultiply", (out => U, &a => T, &b => T) -> ());
        check.transform("multiply", &a.multiply(&b), &theirs);
        theirs = b;
        call!(original, "GrannyPreMultiplyBy", (out => U, &a => T) -> ());
        check.transform("premultiply", &a.multiply(&b), &theirs);
        theirs = a;
        call!(original, "GrannyPostMultiplyBy", (out => U, &b => T) -> ());
        check.transform("postmultiply", &a.multiply(&b), &theirs);
        call!(original, "GrannyBuildInverse", (out => U, &a => T) -> ());
        check.transform("inverse", &a.inverse().unwrap(), &theirs);
        call!(original, "GrannyLinearBlendTransform", (out => U, &a => T, t => f32, &b => T) -> ());
        check.transform("blend", &a.blend(&b, t), &theirs);
        let beside = Transform {
            orientation: near,
            ..Transform::IDENTITY
        };
        call!(original, "GrannyLinearBlendTransformNeighborhooded", (
            out => U, &a => T, t => f32, &b => T, &beside => T
        ) -> ());
        check.transform("blend near", &a.blend_near(&b, t, &near), &theirs);
        call!(original, "GrannySetTransformWithIdentityCheck", (
            out => U, ptr(&a.position) => In, ptr(&a.orientation) => In, ptr(&a.scale_shear) => In
        ) -> ());
        let mut ours = Transform::new(a.position, a.orientation, a.scale_shear);
        ours.find_parts();
        check.transform("parts", &ours, &theirs);

        let theirs = call!(original, "GrannyGetTransformDeterminant", (&a => T) -> f32);
        check.floats("determinant", &[a.determinant()], &[theirs]);
        let mut theirs = v;
        call!(original, "GrannyTransformVectorInPlace", (theirs.as_mut_ptr() => Out, &a => T) -> ());
        check.floats("vector", &a.apply_to_vector(&v), &theirs);
        theirs = v;
        call!(original, "GrannyTransformVectorInPlaceTransposed", (theirs.as_mut_ptr() => Out, &a => T) -> ());
        check.floats("transposed", &a.apply_transposed_to_vector(&v), &theirs);
        theirs = v;
        call!(original, "GrannyTransformPointInPlace", (theirs.as_mut_ptr() => Out, &a => T) -> ());
        check.floats("point", &a.apply_to_point(&v), &theirs);

        call!(original, "GrannyTransformVector", (theirs.as_mut_ptr() => Out, &a => T, ptr(&v) => In) -> ());
        check.floats("vector", &a.apply_to_vector(&v), &theirs);
        call!(original, "GrannyTransformPoint", (theirs.as_mut_ptr() => Out, &a => T, ptr(&v) => In) -> ());
        check.floats("point", &a.apply_to_point(&v), &theirs);
        let mut theirs = [0.0f32; 12];
        call!(original, "GrannyBuildCompositeTransform4x3", (&a => T, theirs.as_mut_ptr() => Out) -> ());
        let whole = a.matrix4();
        let ours: [f32; 12] = std::array::from_fn(|i| whole[i / 3 * 4 + i % 3]);
        check.floats("matrix4x3", &ours, &theirs);

        let mut theirs = [0.0f32; 16];
        call!(original, "GrannyBuildCompositeTransform4x4", (&a => T, theirs.as_mut_ptr() => Out) -> ());
        check.floats("matrix4", &a.matrix4(), &theirs);
        call!(original, "GrannyBuildCompositeTransform", (&a => T, 3 => i32, theirs.as_mut_ptr() => Out) -> ());
        let ours = matrix::transpose3(&a.matrix3());
        check.floats("matrix3", &ours, &theirs[..9]);

        let affine = |m: Matrix4| {
            let mut m = m;
            (m[3], m[7], m[11], m[15]) = (0.0, 0.0, 0.0, 1.0);
            m
        };
        let (c, d) = (affine(m), affine(n));
        let mut theirs = [0.0f32; 16];
        let back = theirs.as_mut_ptr();
        call!(original, "GrannyColumnMatrixMultiply4x4", (back => Out, ptr(&m) => In, ptr(&n) => In) -> ());
        check.floats("4x4 by 4x4", &matrix::multiply4(&m, &n), &theirs);
        call!(original, "GrannyColumnMatrixMultiply4x3", (back => Out, ptr(&c) => In, ptr(&d) => In) -> ());
        check.floats("4x3 by 4x3", &matrix::multiply4x3(&c, &d), &theirs);
        call!(original, "GrannyColumnMatrixMultiply4x3Transpose", (back => Out, ptr(&c) => In, ptr(&d) => In) -> ());
        let ours = matrix::columns(&matrix::multiply4x3(&c, &d));
        check.floats("4x3 by 4x3, columns", &ours, &theirs[..12]);

        let offset = v;
        let by = Similarity {
            offset,
            matrix: three_a,
            back: three_b,
        };
        let mut theirs = a;
        call!(original, "GrannySimilarityTransform", (
            &mut theirs => U, ptr(&offset) => In, ptr(&three_a) => In, ptr(&three_b) => In
        ) -> ());
        let mut ours = a;
        ours.change(&by);
        check.transform("similarity", &ours, &theirs);

        theirs = a;
        call!(original, "GrannyInPlaceSimilarityTransformPosition", (
            ptr(&offset) => In, ptr(&three_a) => In, theirs.position.as_mut_ptr() => Out
        ) -> ());
        call!(original, "GrannyInPlaceSimilarityTransformOrientation", (
            ptr(&three_a) => In, ptr(&three_b) => In, theirs.orientation.as_mut_ptr() => Out
        ) -> ());
        call!(original, "GrannyInPlaceSimilarityTransformScaleShear", (
            ptr(&three_a) => In, ptr(&three_b) => In, theirs.scale_shear.as_mut_ptr() => Out
        ) -> ());
        ours.parts = a.parts;
        check.transform("similarity in parts", &ours, &theirs);
        theirs = a;
        call!(original, "GrannyInPlaceSimilarityTransform", (
            ptr(&offset) => In, ptr(&three_a) => In, ptr(&three_b) => In, theirs.position.as_mut_ptr() => Out,
            theirs.orientation.as_mut_ptr() => Out, theirs.scale_shear.as_mut_ptr() => Out
        ) -> ());
        check.transform("similarity in parts", &ours, &theirs);

        let mut rotation = [0.0f32; 9];
        let mut stretch = [0.0f32; 9];
        let settled = call!(original, "GrannyPolarDecompose", (
            ptr(&three_b) => In, 1e-4 => f32, rotation.as_mut_ptr() => Out, stretch.as_mut_ptr() => Out
        ) -> bool);
        let ours = matrix::polar(&three_b, 1e-4).unwrap();
        check.floats("rotation of a matrix", &ours.rotation, &rotation);
        check.floats("stretch of a matrix", &ours.stretch, &stretch);
        let ours = f32::from(u8::from(ours.settled));
        check.floats("settled", &[ours], &[f32::from(u8::from(settled))]);

        let mut theirs = [0.0f32; 4];
        let back = theirs.as_mut_ptr();
        call!(original, "GrannyConstructQuaternion4", (back => Out, ptr(&v) => In, t * 7.0 => f32) -> ());
        check.floats("around", &quaternion::around(&v, t * 7.0), &theirs);
        let mut theirs = [0.0f32; 9];
        let back = theirs.as_mut_ptr();
        call!(original, "GrannyMatrixEqualsQuaternion3x3", (back => Out, ptr(&near) => In) -> ());
        let turn = quaternion::to_matrix(&near);
        check.floats("matrix of a turn", &turn, &theirs);
        assert!(
            call!(original, "GrannyMatrixInvert3x3", (back => Out, ptr(&three_b) => In) -> bool)
        );
        check.floats("inverse 3x3", &matrix::invert3(&three_b).unwrap(), &theirs);
        let mut theirs = [0.0f32; 4];
        call!(original, "GrannyQuaternionEqualsMatrix3x3", (theirs.as_mut_ptr() => Out, ptr(&turn) => In) -> ());
        check.floats("turn of a matrix", &quaternion::from_matrix(&turn), &theirs);
        let mut theirs = m;
        call!(original, "GrannyEnsureQuaternionContinuity", (4 => i32, theirs.as_mut_ptr() => Out) -> ());
        let mut ours = m;
        quaternion::make_continuous(ours.as_chunks_mut().0);
        check.floats("continuous", &ours, &theirs);
        let mut theirs = [0.0f32; 16];
        assert!(
            call!(original, "GrannyMatrixInvert4x3", (theirs.as_mut_ptr() => Out, ptr(&d) => In) -> bool)
        );
        check.floats("inverse 4x3", &matrix::invert4x3(&d).unwrap(), &theirs);
        let mut theirs = m;
        call!(original, "GrannyInPlaceSimilarityTransform4x3", (
            ptr(&offset) => In, ptr(&three_a) => In, ptr(&three_b) => In, theirs.as_mut_ptr() => Out
        ) -> ());
        check.floats("similarity 4x4", &by.matrix4(&m), &theirs);
    }
    let mut theirs = Transform::ZERO;
    call!(original, "GrannyMakeIdentity", (&mut theirs => *mut Transform) -> ());
    check.transform("identity", &Transform::IDENTITY, &theirs);
    call!(original, "GrannyZeroTransform", (&mut theirs => *mut Transform) -> ());
    check.transform("zero", &Transform::ZERO, &theirs);
    for (what, [good, bad]) in &check.0 {
        println!("{what}: {good} good, {bad} bad");
    }
    assert!(check.0.values().all(|counts| counts[1] == 0));
}
