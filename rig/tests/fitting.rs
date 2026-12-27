//! Making curves from samples.

mod common;

use trove_rig::Moment;
use trove_rig::curve::Format;
use trove_rig::curve::fit::{self, Choice, Fitting};

const PLAIN: Fitting = Fitting {
    degree: 2,
    tolerance: 0.01,
    quaternions: false,
    jumps: None,
    corners: None,
    free_start: true,
    keep_ends: true,
    fewer_knots: false,
    fewer_knots_anyway: false,
};

#[test]
fn stays_close_to_samples() {
    let step = 1.0 / 30.0;
    let wave = |i: usize| {
        let t = i as f32 * step;
        [(t * 3.0).sin(), (t * 2.0).cos() * 4.0, t]
    };
    let samples: Vec<f32> = (0..90).flat_map(wave).collect();
    let choice = Choice {
        formats: &fit::POSITION_FORMATS,
        constant: Format::D3Constant32f,
        reduce: true,
        allow_worse: true,
    };
    let fitted = fit::compress(&samples, 3, step, &PLAIN, &choice).unwrap();
    assert!(fitted.close);
    assert!(fitted.curve.memory() < 90 * 12 / 3);
    for i in 0..90 {
        let at = Moment::new(i as f32 * step, 89.0 * step, step);
        let mut value = [0.0; 3];
        fitted.curve.sample(&at, &mut value);
        let far: f32 = value.iter().zip(wave(i)).map(|(a, b)| (a - b).abs()).sum();
        assert!(far < 0.05, "{far} at {i}");
    }

    let still = [1.0, 2.0, 3.0].repeat(20);
    let fitted = fit::compress(&still, 3, step, &PLAIN, &choice).unwrap();
    assert_eq!(fitted.curve.format(), Format::D3Constant32f);
    let nothing = fit::compress(&[0.0; 60], 3, step, &PLAIN, &choice).unwrap();
    assert!(nothing.curve.is_identity());
    assert!(fit::compress(&still[1..], 3, step, &PLAIN, &choice).is_err());
}

#[cfg(windows)]
#[test]
#[ignore = "needs GRANNY_DLL"]
fn fits_like_the_original() {
    use std::ptr;

    use common::bench::Check;
    use common::original::{Original, call};
    use trove_rig::Curve;
    use trove_rig::curve::{TYPE_NAMES, identity};

    type Address = *const u8;

    /// How the original wants to be told.
    #[repr(C, packed(4))]
    struct Settings {
        degree: i32,
        reduce: i32,
        allow_worse: i32,
        tolerance: f32,
        jumps: f32,
        corners: f32,
        types: *const Address,
        count: i32,
        constant: Address,
        identity: Address,
        nothing: *const f32,
    }

    let original = Original::load();
    let types: Vec<Address> = TYPE_NAMES
        .iter()
        .map(|name| original.exported_type(&format!("GrannyCurveData{name}Type")))
        .collect();
    let mut random = common::random(77);
    let mut check = Check::default();

    let compare = |check: &mut Check, what: &'static str, ours: &Curve, theirs: Address| {
        let dimension = ours.dimension();
        let curve = original.curve(theirs);
        let kind = unsafe { *common::original::pointer(theirs.add(8)) };
        let counts = [ours.len() as i32, ours.degree() as i32];
        let same = kind == ours.format() as u8 && counts == curve.counts();
        check.that(what, same, || {
            format!(
                "{:?} {counts:?} instead of {kind} {:?}",
                ours.format(),
                curve.counts()
            )
        });
        if !same || ours.is_identity() {
            return;
        }
        let size = call!(original, "GrannyCurveGetSize", (theirs => Address) -> i32);
        check.that("size", size as usize == ours.memory(), || {
            format!("{} instead of {size}", ours.memory())
        });
        let mut nothing = vec![0.0; dimension];
        identity(&mut nothing);
        let (knots, controls) = curve.values(ours.len(), &nothing);
        let own: Vec<f32> = (0..ours.len())
            .flat_map(|i| ours.control(i))
            .copied()
            .collect();
        check.floats("controls", &own, &controls);
        if !ours.is_constant() {
            let own: Vec<f32> = (0..ours.len()).map(|i| ours.knot(i)).collect();
            check.floats("knots", &own, &knots);
        }
    };

    for round in 0..30_000 {
        check.place = format!("round {round}");
        let dimension = [3, 4, 9, 1, 3, 4, 9, 7][round % 8];
        let count = 2 + (random() * random() * 150.0) as usize;
        let mut settings = Fitting {
            degree: (random() * 4.0) as usize % 4,
            tolerance: 0.3f32.powf(random() * 10.0),
            quaternions: dimension == 4,
            jumps: (random() < 0.2).then(|| random() * 0.5),
            corners: (random() < 0.2).then(|| random() * 0.2),
            free_start: random() < 0.6,
            keep_ends: random() < 0.6,
            fewer_knots: random() < 0.4,
            fewer_knots_anyway: random() < 0.4,
        };
        if settings.quaternions {
            settings.tolerance *= 0.01;
        }
        // Waves with some noise and jumps, sometimes hardly any movement.
        let size = 0.1f32.powf(random() * 5.0);
        let noise = if random() < 0.3 { random() * 0.1 } else { 0.0 };
        let mut center: Vec<f32> = (0..dimension).map(|_| random() * 4.0 - 2.0).collect();
        if random() < 0.2 {
            identity(&mut center);
        }
        let waves: Vec<[f32; 3]> = (0..dimension)
            .map(|_| [random() * 0.4, random() * 6.0, random()])
            .collect();
        let mut jump = 0.0;
        let mut samples = Vec::new();
        for i in 0..count {
            if random() < 0.02 {
                jump += random() - 0.5;
            }
            let mut sample: Vec<f32> = waves
                .iter()
                .zip(&center)
                .map(|([speed, phase, wide], center)| {
                    center
                        + size * ((i as f32 * speed + phase).sin() * wide + jump + noise * random())
                })
                .collect();
            if settings.quaternions {
                let length = sample.iter().map(|v| v * v).sum::<f32>().sqrt();
                sample.iter_mut().for_each(|v| *v /= length);
            }
            samples.extend(sample);
        }
        if settings.quaternions {
            trove_rig::curve::bspline::align_quaternions(samples.as_chunks_mut().0);
        }
        let flags = [
            (settings.quaternions, 1),
            (settings.jumps.is_some(), 2),
            (settings.corners.is_some(), 4),
            (settings.free_start, 0x10),
            (settings.keep_ends, 0x20),
            (settings.fewer_knots, 0x40),
            (settings.fewer_knots_anyway, 0x80),
        ];
        let flags = flags
            .iter()
            .filter(|flag| flag.0)
            .map(|flag| flag.1)
            .sum::<u32>();
        let formats: Vec<Format> = match dimension {
            3 => fit::POSITION_FORMATS.to_vec(),
            4 => fit::ORIENTATION_FORMATS.to_vec(),
            9 => fit::SCALE_SHEAR_FORMATS.to_vec(),
            _ => vec![Format::K8uC8u, Format::K16uC16u],
        };
        let constant = match dimension {
            3 => Format::D3Constant32f,
            4 => Format::D4Constant32f,
            _ => Format::Constant32f,
        };
        let step = [1.0 / 30.0, 0.04, 1.0][round % 3];
        let solver = call!(original, "GrannyAllocateBSplineSolver", (settings.degree as i32 => i32, count as i32 => i32, dimension as i32 => i32) -> Address);

        let format = match random() {
            x if x < 0.4 => Format::K32fC32f,
            x => formats[(x * 97.0) as usize % formats.len()],
        };
        let ours = fit::fit(&samples, dimension, step, format, &settings).unwrap();
        let (mut close, mut size) = (false, 0);
        let theirs = call!(original, "GrannyFitBSplineToSamples", (
            solver => Address, flags => u32, settings.degree as i32 => i32, settings.tolerance => f32,
            settings.jumps.unwrap_or(0.0) => f32, settings.corners.unwrap_or(0.0) => f32,
            samples.as_ptr() => *const f32, dimension as i32 => i32, count as i32 => i32, step => f32,
            types[format as usize] => Address, 0 => i32, &mut close => *mut bool, &mut size => *mut i32
        ) -> Address);
        check.that("close", close == ours.close, || {
            format!("{} instead of {close}", ours.close)
        });
        compare(&mut check, "fitted", &ours.curve, theirs);
        original.free_curve(theirs);

        let choice = Choice {
            formats: &formats,
            constant,
            reduce: random() < 0.7,
            allow_worse: random() < 0.5,
        };
        let ours = fit::compress(&samples, dimension, step, &settings, &choice).unwrap();
        let mut nothing = [0.0; 16];
        identity(&mut nothing[..dimension]);
        let all: Vec<Address> = formats
            .iter()
            .map(|&format| types[format as usize])
            .collect();
        let theirs = Settings {
            degree: settings.degree as i32,
            reduce: choice.reduce.into(),
            allow_worse: choice.allow_worse.into(),
            tolerance: settings.tolerance,
            jumps: settings.jumps.unwrap_or(0.0),
            corners: settings.corners.unwrap_or(0.0),
            types: all.as_ptr(),
            count: all.len() as i32,
            constant: types[constant as usize],
            identity: types[Format::Identity as usize],
            nothing: nothing.as_ptr(),
        };
        let theirs = call!(original, "GrannyCompressCurve", (
            solver => Address, flags => u32, &theirs => *const Settings, samples.as_ptr() => *const f32,
            dimension as i32 => i32, count as i32 => i32, step => f32, &mut close => *mut bool
        ) -> Address);
        assert_ne!(theirs, ptr::null());
        check.that("compressed close", close == ours.close, || {
            format!("{} instead of {close}", ours.close)
        });
        compare(&mut check, "compressed", &ours.curve, theirs);
        original.free_curve(theirs);
        call!(original, "GrannyDeallocateBSplineSolver", (solver => Address) -> ());
    }
    for degrees in [0.0, 0.1, 1.0, 5.5, 90.0, 180.0, 400.0, -1.0] {
        let theirs =
            call!(original, "GrannyOrientationToleranceFromDegrees", (degrees => f32) -> f32);
        check.floats("turns", &[fit::turn_tolerance(degrees)], &[theirs]);
    }
    check.finish();
}
