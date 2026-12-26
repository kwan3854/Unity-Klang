use super::sofa::Measured;
use super::*;
use klang_spatial::hrtf::{ParametricHead, fibonacci};
use klang_spatial::soundfield::{Vec3, harmonics};
use std::f64::consts::TAU;

/// The parametric head of SPEC 02 with a radius of 95 mm, as somebody would have measured it: 48
/// directions from 40 degrees below the horizon to the top, 1.2 m away, at 44.1 kHz, quiet, 30
/// samples of delay for all, the first ear another 8 samples earlier than in the common delay.
/// Written with h5py 3.14 in the format of netCDF-4, compressed.
const FILE: &[u8] = include_bytes!("head.sofa");

const RATE: u32 = 48_000;
const HEAD: ParametricHead = ParametricHead {
    sample_rate: RATE,
    radius_m: 0.0875,
};

fn args(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

fn fails(result: Result<impl std::fmt::Debug, Failure>, part: &str) {
    let failure = result.unwrap_err();
    assert!(failure.to_string().contains(part), "{failure:?}");
}

/// A head measured from `directions`. The distance is never quite the same, the microphones are
/// quiet, and `colour` is what they and the loudspeaker add.
fn measure(directions: &[Vec3], colour: &[f32]) -> Measured {
    let mut measured = Measured {
        sample_rate: RATE,
        places: Vec::new(),
        responses: Vec::new(),
        delays: Vec::new(),
    };
    for (index, direction) in directions.iter().enumerate() {
        let late = index * 7 % 23;
        let distance = 1.2 + late as f32 * 0.002;
        let ears = HEAD.response(*direction).unwrap().map(|ear| {
            let mut out = vec![0.0; ear.len() + 64];
            for (at, x) in ear.iter().enumerate() {
                for (more, tap) in colour.iter().enumerate() {
                    out[at + late + more] += 0.01 * x * tap;
                }
            }
            out
        });
        measured.places.push(direction.map(|x| x * distance));
        measured.responses.push(ears);
        measured.delays.push([100.5; 2]);
    }
    measured
}

/// The transform of `x` at one frequency.
fn at(x: &[f32], hz: f64) -> [f64; 2] {
    let mut sum = [0.0; 2];
    for (index, x) in x.iter().enumerate() {
        let (sin, cos) = (TAU * hz * index as f64 / f64::from(RATE)).sin_cos();
        sum[0] += f64::from(*x) * cos;
        sum[1] -= f64::from(*x) * sin;
    }
    sum
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values.fold((0.0, 0.0), |(sum, count), x| (sum + x, count + 1.0));
    sum / count
}

/// Levels per ear and direction in dB, and the time between the ears in seconds, both from
/// frequencies between `low` and `high`.
fn hear(ears: &[[Vec<f32>; 2]], low: f64, high: f64) -> (Vec<f64>, Vec<f64>) {
    let steps: Vec<f64> = (0..8)
        .map(|i| low * (high / low).powf((f64::from(i) + 0.5) / 8.0))
        .collect();
    let mut levels = Vec::new();
    let mut times = Vec::new();
    for ears in ears {
        let [left, right] = ears
            .each_ref()
            .map(|ear| steps.iter().map(|hz| at(ear, *hz)));
        for ear in [left.clone(), right.clone()] {
            levels.push(10.0 * mean(ear.map(|[a, b]| a * a + b * b)).log10());
        }
        let phases = left.zip(right).zip(&steps).map(|(([a, b], [c, d]), hz)| {
            let turn = (b * c - a * d).atan2(a * c + b * d);
            -turn / (TAU * hz)
        });
        times.push(mean(phases));
    }
    (levels, times)
}

#[test]
fn the_decoder_of_a_measured_head_sounds_like_the_head() {
    // Nothing from below 45 degrees, as in many data sets.
    let mut grid = fibonacci(440);
    grid.retain(|[_, up, _]| *up > -0.7);
    let measured = measure(&grid, &[1.0]);
    let (filters, report) = fit::filters(&measured, 2, 128).unwrap();
    println!("{report}");
    assert_eq!(filters.coefficients.len(), 2 * 9 * 128);
    assert!(!filters.symmetric && filters.latency_frames == 40.0);
    assert!((filters.head_radius_m - 0.0875).abs() < 0.004, "{report}");
    assert!((30.0..50.0).contains(&report.hole_deg) && report.misfit_us < 30.0);
    assert_eq!((report.used, report.measured), (grid.len(), grid.len()));

    let around = fibonacci(100);
    let around = around.iter().filter(|[_, up, _]| *up > -0.6);
    let (own, field): (Vec<_>, Vec<_>) = around
        .map(|d| (HEAD.response(*d).unwrap(), filters.response(&harmonics(*d))))
        .unzip();
    for (low, high, limit) in [
        (200.0, 1_000.0, 0.5),
        (1_000.0, 4_000.0, 2.0),
        (4_000.0, 16_000.0, 2.0),
    ] {
        let (own, field) = (hear(&own, low, high).0, hear(&field, low, high).0);
        // The colour that all directions share is gone on purpose.
        let apart = || own.iter().zip(&field).map(|(own, field)| field - own);
        let shared = mean(apart());
        let error = mean(apart().map(|x| (x - shared).abs()));
        println!("{low} to {high} Hz: {error:.2} dB, {shared:+.2} dB shared");
        assert!(error < limit, "{low} Hz: {error}");
    }
    let (own, field) = (hear(&own, 300.0, 700.0).1, hear(&field, 300.0, 700.0).1);
    let error = 1e6
        * mean(
            own.iter()
                .zip(&field)
                .map(|(own, field)| (own - field).abs()),
        );
    println!("time between the ears: {error:.1} us");
    assert!(error < 40.0, "{error}");
}

#[test]
fn neither_loudspeaker_nor_level_nor_distance_matter() {
    let grid = fibonacci(200);
    let plain = measure(&grid, &[1.0]);
    let mut other = measure(&grid, &[2.0, 0.8, -0.2]);
    // Somebody measured the closest ones once more from half the distance.
    for index in 0..20 {
        other.places.push(other.places[index].map(|x| 0.5 * x));
        let ears = other.responses[index]
            .each_ref()
            .map(|ear| ear.iter().map(|x| 3.0 * x).collect());
        other.responses.push(ears);
        other.delays.push([0.0; 2]);
    }
    let (plain, _) = fit::filters(&plain, 2, 128).unwrap();
    let (other, report) = fit::filters(&other, 2, 128).unwrap();
    assert_eq!((report.used, report.measured), (200, 220));
    let energy = |x: &[f32]| x.iter().map(|x| f64::from(x * x)).sum::<f64>();
    let pairs = plain.coefficients.iter().zip(&other.coefficients);
    let apart: Vec<f32> = pairs.map(|(a, b)| a - b).collect();
    let error = 10.0 * (energy(&apart) / energy(&plain.coefficients)).log10();
    println!("{report}; {error:.1} dB apart");
    assert!(error < -33.0, "{error}");
}

#[test]
fn sets_that_no_decoder_fits_are_refused() {
    let grid = fibonacci(60);
    let good = measure(&grid, &[1.0]);
    let tried = |edit: &dyn Fn(&mut Measured)| {
        let mut set = good.clone();
        edit(&mut set);
        fit::filters(&set, 2, 128)
    };
    assert!(tried(&|_| {}).is_ok());
    fails(tried(&|set| set.places[7] = [0.0; 3]), "inside of the head");
    fails(tried(&|set| set.places.truncate(17)), "at least 18");
    fails(
        tried(&|set| set.responses[3][1].fill(0.0)),
        "response 3 is silent",
    );
    fails(
        tried(&|set| set.responses.iter_mut().for_each(|ears| ears.reverse())),
        "right ear",
    );
    // From in front only.
    let front = |set: &mut Measured| set.places.iter_mut().for_each(|p| p[2] = p[2].abs());
    fails(tried(&front), "hole");
    fails(fit::filters(&good, 2, 32), "32 taps are not enough");
}

#[test]
fn a_file_becomes_a_table() {
    let folder = std::env::temp_dir().join(format!("klang-bake-hrtf-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let [input, output] = ["head.sofa", "head.klhr"].map(|name| folder.join(name));
    fs::write(&input, FILE).unwrap();
    let paths = [&input, &output].map(|path| path.to_str().unwrap().to_owned());
    for (options, rate, order, taps, latency) in [
        ("", 48_000, 2, 128, 40.0),
        ("--order 1 --rate 44100 --taps 64", 44_100, 1, 64, 37.0),
        ("--rate 96000", 96_000, 2, 256, 80.0),
    ] {
        let args = [paths.to_vec(), args(options)].concat();
        run(&args).unwrap();
        let bytes = fs::read(&output).unwrap();
        let numbers: Vec<[u8; 4]> = bytes.as_chunks::<4>().0.to_vec();
        let whole = |index: usize| u32::from_le_bytes(numbers[index]);
        let real = |index: usize| f32::from_le_bytes(numbers[index]);
        assert_eq!(numbers[0], MAGIC);
        assert_eq!([1, 2, 3, 4, 5].map(whole), [FORMAT, rate, order, taps, 0]);
        assert_eq!(real(6), latency);
        assert!((real(7) - 0.095).abs() < 0.004, "{}", real(7));
        assert_eq!(bytes[32..HEADER], *Sha256::digest(FILE));
        let count = 2 * (order + 1).pow(2) * taps;
        assert_eq!(numbers.len(), 16 + count as usize);
        // The omnidirectional channel of each ear passes bass as it is.
        let bass: f32 = (16..16 + taps as usize).map(real).sum();
        assert!((0.7..1.4).contains(&bass), "{bass}");
    }
    // Nothing else is left behind.
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    let nowhere = [
        paths[0].clone(),
        folder.join("no/x.klhr").to_str().unwrap().to_owned(),
    ];
    fails(run(&nowhere), "cannot write");
    fails(
        run(&[paths[1].clone(), paths[0].clone()]),
        "not a SOFA file",
    );
    fails(run(&args("/no/such.sofa x.klhr")), "cannot read");
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_file_says_where_things_are() {
    let measured = sofa::read(FILE, 44_100).unwrap();
    assert_eq!((measured.places.len(), measured.responses.len()), (48, 48));
    assert!(measured.delays.iter().all(|d| *d == [30.0; 2]));
    // The third one of the first ring is at 90 degrees, which is on the left in SOFA.
    let [right, up, forward] = measured.places[2];
    let (sin, cos) = (-40f32).to_radians().sin_cos();
    let error = [right + 1.2 * cos, up - 1.2 * sin, forward].map(f32::abs);
    assert!(error.iter().all(|x| *x < 1e-5), "{:?}", measured.places[2]);
    let first = |ear: &[f32]| ear.iter().position(|x| x.abs() > 1e-3).unwrap();
    let [left, right] = &measured.responses[2];
    assert!(first(left) + 15 < first(right));
}

/// What comes from the internet may be cut off or changed anywhere.
#[test]
fn broken_files_are_refused() {
    fails(sofa::read(b"", RATE), "not a SOFA file");
    fails(sofa::read(&[0; 4_096], RATE), "not a SOFA file");
    for length in (0..FILE.len()).step_by(1_999) {
        let _ = sofa::read(&FILE[..length], RATE);
    }
    let mut seed = 1u32;
    for _ in 0..200 {
        let mut bytes = FILE.to_vec();
        for _ in 0..4 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = seed as usize % bytes.len();
            bytes[at] ^= (seed >> 24) as u8;
        }
        if let Ok(measured) = sofa::read(&bytes, 44_100) {
            let _ = fit::filters(&measured, 1, 64);
        }
    }
}

#[test]
fn wrong_arguments_get_the_usage() {
    for line in [
        "",
        "in.sofa",
        "in.sofa out.klhr more",
        "in.sofa in.sofa",
        "in.sofa out.klhr --order",
        "in.sofa out.klhr --order 3",
        "in.sofa out.klhr --order two",
        "in.sofa out.klhr --rate 8000",
        "in.sofa out.klhr --taps 100",
        "in.sofa out.klhr --taps 272",
        "in.sofa out.klhr --size 1",
    ] {
        assert!(matches!(run(&args(line)), Err(Failure::Usage(_))), "{line}");
    }
    let options = |line| Options::parse(&args(line)).unwrap();
    let full = options("--taps 64 in.sofa --order 1 out.klhr --rate 44100");
    assert_eq!((full.order, full.rate, full.taps), (1, 44_100, 64));
    assert_eq!(options("a b").taps, 128);
    // As long in time, as far as a table goes.
    assert_eq!(options("a b --rate 88200").taps, 240);
    assert_eq!(options("a b --rate 192000").taps, 256);
}
