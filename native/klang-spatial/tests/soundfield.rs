//! The maths of the soundfield (SPEC 04 sections 2.1 to 2.4), with gates N7.1 and N7.2.
#![allow(clippy::unwrap_used)]

use klang_spatial::hrtf::{Filters, HrtfSet, ParametricHead, dual_band, fibonacci, mag_ls};
use klang_spatial::reflections::{EarlyReflectionEngine, MAX_TAP_S, Spread};
use klang_spatial::soundfield::*;
use klang_spatial::{
    Align, BLOCK, BinauralCues, BinauralPanner, EarlyReflection, OutputMode, Planar, common_delay,
};
use std::f64::consts::TAU;

const FS: u32 = 48_000;
const HEAD: ParametricHead = ParametricHead {
    sample_rate: FS,
    radius_m: 0.0875,
};

/// xorshift, so that every run sees the same poses.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.
    }

    fn unit(&mut self) -> Vec3 {
        loop {
            let v = [self.next(), self.next(), self.next()];
            let length = dot(v, v).sqrt();
            if (0.1..1.).contains(&length) {
                return v.map(|x| x / length);
            }
        }
    }
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Right, up and forward of a random head.
fn pose(random: &mut Random) -> [Vec3; 3] {
    loop {
        let forward = random.unit();
        let right = cross(random.unit(), forward);
        let length = dot(right, right).sqrt();
        if length > 0.1 {
            let right = right.map(|x| x / length);
            return [right, cross(forward, right), forward];
        }
    }
}

fn largest(a: &[f32], b: &[f32]) -> f32 {
    let pairs = a.iter().zip(b);
    pairs.map(|(a, b)| (a - b).abs()).fold(0., f32::max)
}

#[test]
fn n7_1_a_turned_field_is_the_field_of_a_turned_world() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut worst = [0f32; 2];
    for _ in 0..1_000 {
        let head @ [right, up, forward] = pose(&mut random);
        let source = random.unit();
        let local = head.map(|axis| dot(axis, source));
        // The width does not depend on the direction, so it may be anything.
        let width = random.next();
        let turned = Rotation::new(right, up, forward).turn(&aim(source, width));
        let direct = aim(local, width);
        for (order, worst) in [1, 2].into_iter().zip(&mut worst) {
            let count = channels(order);
            *worst = worst.max(largest(&turned[..count], &direct[..count]));
        }
    }
    println!(
        "N7.1 largest error over 1,000 poses: order 1 {:.1e}, order 2 {:.1e}",
        worst[0], worst[1]
    );
    assert!(worst.iter().all(|error| *error <= 1e-5), "{worst:?}");
}

#[test]
fn harmonics_follow_ambix() {
    // Ahead is +X, left is +Y, up is +Z.
    let gains = [[0., 0., 1.], [-1., 0., 0.], [0., 1., 0.]].map(harmonics);
    assert_eq!(gains.map(|g| g[3]), [1., 0., 0.]);
    assert_eq!(gains.map(|g| g[1]), [0., 1., 0.]);
    assert_eq!(gains.map(|g| g[2]), [0., 0., 1.]);
    // SN3D: the squares of every degree add up to one, in any direction.
    let mut random = Random(7);
    for _ in 0..100 {
        let g = harmonics(random.unit());
        for degree in [0..1, 1..4, 4..9] {
            let power: f32 = g[degree].iter().map(|x| x * x).sum();
            assert!((power - 1.).abs() < 1e-5);
        }
    }
    // Mirroring the world changes the sign of the channels that lean to the side.
    let d = random.unit();
    let mirrored = harmonics([-d[0], d[1], d[2]]);
    for ((a, b), sign) in harmonics(d).into_iter().zip(mirrored).zip(MIRROR) {
        assert!((a * sign - b).abs() < 1e-6);
    }
}

#[test]
fn a_wide_source_is_the_mean_of_its_points() {
    let mut random = Random(99);
    let middle = random.unit();
    let points = fibonacci(200_000);
    for degrees in [30f32, 90., 150., 180.] {
        let edge = degrees.to_radians().cos();
        let (mut sum, mut count) = ([0f64; CHANNELS], 0.);
        for point in points.iter().filter(|point| dot(**point, middle) >= edge) {
            for (sum, y) in sum.iter_mut().zip(harmonics(*point)) {
                *sum += f64::from(y);
            }
            count += 1.;
        }
        let mean = sum.map(|x| (x / count) as f32);
        let error = largest(&mean, &aim(middle, edge));
        assert!(error < 2e-3, "{degrees} degrees: {error}");
    }
    // All around is no direction at all.
    let all = aim(middle, -1.);
    assert_eq!(all[0], 1.);
    assert!(all[1..].iter().all(|gain| *gain == 0.));
}

#[test]
fn a_moving_head_turns_the_field_in_steps_too_small_to_hear() {
    // 720 degrees per second are 0.96 degrees per block.
    let head = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Rotation::new([cos, 0., -sin], [0., 1., 0.], [sin, 0., cos])
    };
    let source = harmonics([0.6, 0.48, 0.64]);
    let mut field = [[0f32; BLOCK]; CHANNELS];
    encode(&[1.; BLOCK], &source, &source, &mut field);
    let mut out = [[0f32; BLOCK]; CHANNELS];
    head(0.96).apply(&head(0.), &field, &mut out);
    for (index, t) in (1..=BLOCK).enumerate() {
        let exact = head(0.96 * t as f32 / BLOCK as f32).turn(&source);
        let got: Gains = std::array::from_fn(|channel| out[channel][index]);
        assert!(largest(&exact, &got) < 1e-4);
    }
    // Order 1 has no more than its four channels, and a head that rests changes nothing.
    let mut out = [[1f32; BLOCK]; CHANNELS];
    Rotation::NONE.apply(&Rotation::NONE, &field[..4], &mut out);
    assert_eq!(out[..4], field[..4]);
    assert!(out[4..].iter().flatten().all(|x| *x == 0.));
}

/// Six reflections in seconds, with their gains and unit vectors to where they come from.
type Walls = [(f32, f32, Vec3); 6];

#[test]
fn reflections_come_from_their_images() {
    const LATER: f32 = 40.;
    const EARLY: f32 = 0.8;
    // 25 ms in whole blocks: 1,200 frames are 18.75 of them.
    const FADE: usize = 19 * BLOCK;
    const CHANGE: usize = 100;
    const BLOCKS: usize = 240;

    let mut random = Random(7);
    // The last one comes so late that the line has no room for all of the common delay.
    let mut walls = |seconds: [f32; 6], gains: [f32; 6]| -> Walls {
        std::array::from_fn(|i| (seconds[i], gains[i], random.unit()))
    };
    let before = walls(
        [0.0031, 0.0052, 0.0113, 0.0204, 0.0407, 0.1199],
        [0.5, -0.4, 0.3, 0., 0.2, 0.6],
    );
    let after = walls(
        [0.0012, 0.0061, 0.0098, 0.0301, 0.0502, 0.0704],
        [0.3, 0.6, 0., -0.2, 0.4, 0.1],
    );
    let ways = [(); 3].map(|()| harmonics(random.unit()));
    let mut sound = vec![0f32; BLOCKS * BLOCK];
    sound.fill_with(|| 0.5 * random.next());

    // The direct sound rests, moves and rests, before, during and after the change of the taps, and
    // the reflections get softer until there are none.
    let way = |block: usize| -> Gains {
        let at = |from: usize| ((block as f32 - from as f32) / 5.).clamp(0., 1.);
        std::array::from_fn(|i| {
            let first = ways[0][i] + (ways[1][i] - ways[0][i]) * at(20);
            first + (ways[2][i] - first) * at(CHANGE + 5)
        })
    };
    let loud = |block: usize| match block {
        0..150 => 1.,
        150..160 => 1. - (block - 150) as f32 / 20.,
        160..200 => 0.5,
        200..210 => (210 - block) as f32 / 20.,
        _ => 0.,
    };

    let set = |engine: &mut EarlyReflectionEngine, walls: &Walls| {
        let taps = walls.map(|(delay_s, gain, [right, ..])| EarlyReflection {
            delay_s,
            gain,
            pan: right,
        });
        engine.set_images(taps, EARLY, &walls.map(|(_, _, image)| image), LATER);
    };
    // One sample of one channel, straight from the definition.
    let reflected = |walls: &Walls, channel: usize, n: usize| -> f64 {
        let taps = walls.iter().map(|(seconds, gain, [right, up, forward])| {
            let delay = (seconds * FS as f32 + LATER).min(MAX_TAP_S * FS as f32);
            let past = n.checked_sub(delay.round() as usize);
            let x = past.map_or(0., |n| f64::from(sound[n]));
            let y = [1., -right, *up, *forward][channel];
            x * f64::from(gain * y * EARLY)
        });
        taps.sum()
    };

    for count in [4, CHANNELS] {
        let mut engines = [(); 2].map(|()| EarlyReflectionEngine::new(FS).unwrap());
        for engine in &mut engines {
            set(engine, &before);
        }
        let [engine, speakers] = &mut engines;
        for (block, x) in sound.as_chunks::<BLOCK>().0.iter().enumerate() {
            if block == CHANGE {
                set(engine, &after);
                set(speakers, &after);
            }
            let mut field = [[0f32; BLOCK]; CHANNELS];
            let mut ears: Planar = [[0f32; BLOCK]; 2];
            let spread = Spread {
                channels: &mut field[..count],
                gain: [loud(block), loud(block + 1)],
                direct: Some([way(block), way(block + 1)]),
            };
            engine.process_images(x, Some(&mut ears), Some(spread));

            for i in 0..BLOCK {
                let n = block * BLOCK + i;
                let t = (i + 1) as f32 / BLOCK as f32;
                let mix = |from: f32, to: f32| f64::from(from + (to - from) * t);
                let gain = mix(loud(block), loud(block + 1));
                let new = (n + 1).saturating_sub(CHANGE * BLOCK) as f64 / FADE as f64;
                let new = new.min(1.);
                for (channel, got) in field.iter().enumerate() {
                    let mut exact = 0.;
                    if channel < count {
                        exact = f64::from(x[i]) * mix(way(block)[channel], way(block + 1)[channel]);
                    }
                    if channel < 4 {
                        let old = reflected(&before, channel, n);
                        exact += gain * (old + new * (reflected(&after, channel, n) - old));
                    }
                    let error = (f64::from(got[i]) - exact).abs();
                    assert!(
                        error < 2e-6,
                        "{count} channels, {block}, {channel}: {error}"
                    );
                }
            }
            // The ears hear what they hear without a field.
            let mut alone: Planar = [[0f32; BLOCK]; 2];
            speakers.process_block(x, &mut alone);
            assert_eq!(ears, alone);
        }
    }
}

/// Field of random noise, `count` blocks of nine channels.
fn noise(random: &mut Random, count: usize) -> Vec<[Samples; CHANNELS]> {
    let mut field = vec![[[0f32; BLOCK]; CHANNELS]; count];
    for x in field.as_flattened_mut().as_flattened_mut() {
        *x = random.next();
    }
    field
}

/// What the filters make of a field, straight from the definition.
fn definition(filters: &Filters, field: &[[Samples; CHANNELS]]) -> [Vec<f32>; 2] {
    let count = channels(filters.order);
    std::array::from_fn(|ear| {
        let mut out = vec![0f64; field.len() * BLOCK];
        for channel in 0..count {
            let mirrored = filters.symmetric && ear == 1;
            let sign = if mirrored { MIRROR[channel] } else { 1. };
            let place = if filters.symmetric {
                channel
            } else {
                ear * count + channel
            };
            let taps = filters
                .coefficients
                .chunks(filters.taps)
                .nth(place)
                .unwrap();
            let x: Vec<f32> = field.iter().flat_map(|block| block[channel]).collect();
            for (index, out) in out.iter_mut().enumerate() {
                for (tap, x) in taps.iter().zip(x[..=index].iter().rev()) {
                    *out += f64::from(sign * tap * x);
                }
            }
        }
        out.iter().map(|x| *x as f32).collect()
    })
}

fn random_filters(random: &mut Random, order: u32, taps: usize, symmetric: bool) -> Filters {
    let count = channels(order) * taps * if symmetric { 1 } else { 2 };
    Filters {
        order,
        taps,
        symmetric,
        latency_frames: 0.,
        head_radius_m: 0.0875,
        coefficients: (0..count).map(|_| random.next() * 0.1).collect(),
    }
}

#[test]
fn the_decoder_is_the_sum_of_its_filters() {
    let mut random = Random(5);
    let field = noise(&mut random, 12);
    let sound: Vec<Frames> = field.iter().map(Frames::new).collect();
    for order in [1, 2] {
        for symmetric in [true, false] {
            for taps in [16, 64, 80, 128, 240, 256, 512] {
                let filters = random_filters(&mut random, order, taps, symmetric);
                let table = filters.table().unwrap();
                assert_eq!(table.blocks(), taps.div_ceil(BLOCK));
                let exact = definition(&filters, &field);
                let mut memory = Memory::new(table.blocks());
                for now in 0..field.len() {
                    let blocks = |back: usize| Some(&sound[now.checked_sub(back)?]);
                    // With and without the transforms of the block before.
                    for memory in [None, Some(&mut memory)] {
                        let mut out: Planar = [[0.; BLOCK]; 2];
                        table.decode(None, blocks, memory, &mut out);
                        for (out, exact) in out.iter().zip(&exact) {
                            let error = largest(out, &exact[now * BLOCK..][..BLOCK]);
                            assert!(error < 1e-5, "order {order}, {taps} taps: {error}");
                        }
                    }
                    if now == 7 {
                        memory.forget();
                    }
                }
            }
        }
    }
    // No sound at all is no sound at all.
    let table = random_filters(&mut random, 2, 128, true).table().unwrap();
    let mut out: Planar = [[0.; BLOCK]; 2];
    table.decode(None, |_| None, None, &mut out);
    assert_eq!(out, [[0.; BLOCK]; 2]);
}

#[test]
fn one_table_hands_over_to_another() {
    let mut random = Random(6);
    let sound: Vec<Frames> = noise(&mut random, 6).iter().map(Frames::new).collect();
    let blocks = |back: usize| Some(&sound[5usize.checked_sub(back)?]);
    let alone = |filters: &Filters| {
        let mut out: Planar = [[0.; BLOCK]; 2];
        filters
            .table()
            .unwrap()
            .decode(None, blocks, None, &mut out);
        out
    };
    // Of any shape.
    let old = random_filters(&mut random, 1, 256, false);
    let new = random_filters(&mut random, 2, 128, true);
    let mut out: Planar = [[0.; BLOCK]; 2];
    let (before, table) = (old.table().unwrap(), new.table().unwrap());
    table.decode(Some((&before, [0.25, 0.5])), blocks, None, &mut out);
    let (a, b) = (alone(&old), alone(&new));
    for ear in 0..2 {
        for index in 0..BLOCK {
            let share = 0.25 + 0.25 * (index + 1) as f32 / BLOCK as f32;
            let exact = a[ear][index] * (1. - share) + b[ear][index] * share;
            assert!((out[ear][index] - exact).abs() < 1e-5);
        }
    }
    // Two of the same shape make one that lies between them.
    let other = random_filters(&mut random, 2, 128, true);
    let mut between = other.table().unwrap();
    assert!(between.blend(&table, 0.25) && !between.blend(&before, 0.25));
    let mut out: Planar = [[0.; BLOCK]; 2];
    between.decode(None, blocks, None, &mut out);
    let c = alone(&other);
    for ((out, b), c) in out
        .iter()
        .flatten()
        .zip(b.iter().flatten())
        .zip(c.iter().flatten())
    {
        assert!((out - (0.25 * b + 0.75 * c)).abs() < 1e-5);
    }
}

// ---- Against the HRTF itself ---------------------------------------------------------------------

/// Edges of the bands of section 2.6 in Hz.
const BANDS: [f64; 6] = [100., 700., 1_500., 4_000., 8_000., 16_000.];
const SIZE: usize = 1_024;

/// Turns per bin and sample, once for all.
struct Dft(Vec<[f64; 2]>);

impl Dft {
    fn new() -> Self {
        let turn = |i| (TAU * i as f64 / SIZE as f64).sin_cos();
        Self((0..SIZE).map(turn).map(|(sin, cos)| [cos, -sin]).collect())
    }

    fn spectrum(&self, x: &[f32]) -> Vec<[f64; 2]> {
        let bin = |bin: usize| {
            let mut sum = [0f64; 2];
            for (index, x) in x.iter().enumerate() {
                let [re, im] = self.0[bin * index % SIZE];
                sum[0] += f64::from(*x) * re;
                sum[1] += f64::from(*x) * im;
            }
            sum
        };
        (0..SIZE / 2 + 1).map(bin).collect()
    }
}

fn power([re, im]: [f64; 2]) -> f64 {
    re * re + im * im
}

fn hz(bin: usize) -> f64 {
    bin as f64 * f64::from(FS) / SIZE as f64
}

/// Level of a band in dB: the mean over its bins.
fn level(spectrum: &[[f64; 2]], from: f64, to: f64) -> f64 {
    let bins = spectrum.iter().enumerate();
    let inside = bins.filter(|(bin, _)| (from..to).contains(&hz(*bin)));
    let (sum, count) = inside.fold((0., 0.), |(sum, n), (_, x)| (sum + power(*x), n + 1.));
    10. * (sum / count).log10()
}

/// Delay of the left ear behind the right one in seconds: the peak of the correlation of both ears
/// below 1.5 kHz.
fn itd([left, right]: &[Vec<[f64; 2]>; 2]) -> f64 {
    let correlation = |seconds: f64| -> f64 {
        let bins = left.iter().zip(right).enumerate().skip(1);
        bins.take_while(|(bin, _)| hz(*bin) < 1_500.)
            .map(|(bin, (l, r))| {
                let (sin, cos) = (TAU * hz(bin) * seconds).sin_cos();
                let cross = [l[0] * r[0] + l[1] * r[1], l[1] * r[0] - l[0] * r[1]];
                cross[0] * cos - cross[1] * sin
            })
            .sum()
    };
    let best = |from: f64, to: f64, step: f64| {
        let count = ((to - from) / step).round() as usize;
        let candidates = (0..=count).map(|i| from + step * i as f64);
        candidates
            .max_by(|a, b| correlation(*a).total_cmp(&correlation(*b)))
            .unwrap()
    };
    let coarse = best(-1e-3, 1e-3, 2e-5);
    best(coarse - 2e-5, coarse + 2e-5, 5e-7)
}

struct Accuracy {
    bands: [f64; 5],
    ild: f64,
    itd_mean: f64,
    itd_p95: f64,
}

/// How far a table is from the direct HRTF, over 300 directions that it was not made from.
fn accuracy(table: &Filters) -> Accuracy {
    let dft = Dft::new();
    let directions = fibonacci(300);
    let (mut bands, mut ild, mut itds) = ([0f64; 5], 0., Vec::new());
    for direction in &directions {
        let exact = HEAD.response(*direction).unwrap();
        let exact = exact.each_ref().map(|ear| dft.spectrum(ear));
        let got = table.response(&harmonics(*direction));
        let got = got.each_ref().map(|ear| dft.spectrum(ear));
        for (exact, got) in exact.iter().zip(&got) {
            for (sum, edges) in bands.iter_mut().zip(BANDS.windows(2)) {
                let difference = level(got, edges[0], edges[1]) - level(exact, edges[0], edges[1]);
                *sum += 0.5 * difference.abs();
            }
        }
        let side = |ears: &[Vec<[f64; 2]>; 2]| {
            level(&ears[0], 1_500., 8_000.) - level(&ears[1], 1_500., 8_000.)
        };
        ild += (side(&got) - side(&exact)).abs();
        itds.push((itd(&got) - itd(&exact)).abs() * 1e6);
    }
    itds.sort_by(f64::total_cmp);
    let count = directions.len() as f64;
    Accuracy {
        bands: bands.map(|sum| sum / count),
        ild: ild / count,
        itd_mean: itds.iter().sum::<f64>() / count,
        itd_p95: itds[directions.len() * 95 / 100],
    }
}

fn report(name: &str, a: &Accuracy) {
    let [b0, b1, b2, b3, b4] = a.bands;
    println!(
        "{name:<24} level {b0:.2} {b1:.2} {b2:.2} {b3:.2} {b4:.2} dB, ILD {:.2} dB, \
         ITD mean {:.1} p95 {:.1} us",
        a.ild, a.itd_mean, a.itd_p95
    );
}

#[test]
fn n7_2_order_two_is_close_to_the_head_it_was_made_from() {
    let set = HEAD.set().unwrap();
    let table = mag_ls(&set, 2, 128).unwrap();
    assert!(table.symmetric && table.taps == 128 && table.latency_frames == 40.);
    let magnitude = accuracy(&table);
    report("N7.2 order 2 MagLS 128", &magnitude);
    // For the report, not for the gate.
    report("order 2 MagLS 64", &accuracy(&mag_ls(&set, 2, 64).unwrap()));
    report(
        "order 1 MagLS 128",
        &accuracy(&mag_ls(&set, 1, 128).unwrap()),
    );
    report(
        "order 2 dual band 128",
        &accuracy(&dual_band(&set, 2, 128).unwrap()),
    );
    report(
        "order 1 dual band 128",
        &accuracy(&dual_band(&set, 1, 128).unwrap()),
    );

    for (error, limit) in magnitude.bands.iter().zip([0.5, 1.5, 1.5, 1.0, 1.0]) {
        assert!(*error <= limit, "{:?}", magnitude.bands);
    }
    assert!(magnitude.ild <= 1.0, "{}", magnitude.ild);
    assert!(magnitude.itd_mean <= 40., "{}", magnitude.itd_mean);
    assert!(magnitude.itd_p95 <= 80., "{}", magnitude.itd_p95);
}

#[test]
fn half_a_table_is_enough_for_a_symmetric_head() {
    let set = HEAD.set().unwrap();
    let one = mag_ls(&set, 2, 128).unwrap();
    let both = HrtfSet {
        symmetric: false,
        ..set
    };
    let two = mag_ls(&both, 2, 128).unwrap();
    assert_eq!(one.coefficients.len() * 2, two.coefficients.len());
    // The full table differs only by what 400 directions are off balance.
    let gains = harmonics([0.8, 0., 0.6]);
    let (one, two) = (one.response(&gains), two.response(&gains));
    for (one, two) in one.iter().zip(&two) {
        let loudest = two.iter().fold(0f32, |a, b| a.max(b.abs()));
        let error = largest(one, two) / loudest;
        assert!(error < 0.05, "{error}");
    }
}

#[test]
fn tables_of_every_size_are_finite_and_wrong_ones_refused() {
    for rate in [22_050, 44_100, 96_000, 192_000] {
        let head = ParametricHead {
            sample_rate: rate,
            radius_m: 0.0875,
        };
        let set = head.set().unwrap();
        for (order, taps) in [(1, 64), (2, 256)] {
            for table in [mag_ls(&set, order, taps), dual_band(&set, order, taps)] {
                let table = table.unwrap();
                assert_eq!(table.coefficients.len(), channels(order) * taps);
                assert!(
                    table
                        .coefficients
                        .iter()
                        .all(|x| x.is_finite() && x.abs() < 4.)
                );
                assert_eq!(table.table().unwrap().taps(), taps);
            }
        }
    }
    let set = HEAD.set().unwrap();
    assert!(mag_ls(&set, 0, 128).is_none() && mag_ls(&set, 3, 128).is_none());
    assert!(mag_ls(&set, 2, 0).is_none());
    assert!(
        ParametricHead {
            sample_rate: 8_000,
            ..HEAD
        }
        .set()
        .is_none()
    );
    assert!(HrtfTable::new(2, true, 40., 0.0875, &[0.; 100]).is_none());
    assert!(HrtfTable::new(3, true, 40., 0.0875, &[0.; 1_600]).is_none());
}

// ---- Voices beside the field ---------------------------------------------------------------------

/// Plays noise from a direction and returns both ears.
fn play(
    panner: &mut BinauralPanner,
    x: &[f32],
    mut align: impl FnMut(usize) -> Option<Align>,
) -> [Vec<f32>; 2] {
    let mut ears = [Vec::new(), Vec::new()];
    for (index, x) in x.as_chunks::<BLOCK>().0.iter().enumerate() {
        let mut out = [[0f32; BLOCK]; 2];
        match align(index) {
            Some(align) => panner.process_aligned(x, &align, &mut out),
            None => panner.process_block(x, &mut out),
        }
        for (ear, out) in ears.iter_mut().zip(&out) {
            ear.extend(out);
        }
    }
    ears
}

#[test]
fn the_common_delay_moves_both_ears_and_changes_nothing_else() {
    let mut random = Random(11);
    let x: Vec<f32> = (0..64 * BLOCK).map(|_| random.next() * 0.5).collect();
    for rate in [22_050, 48_000, 96_000, 192_000] {
        let delay = common_delay(rate) as usize;
        // The same whole number of frames on either side, so that no interpolation is involved.
        let mut cues = BinauralCues::toward([0.5, 0.3, 0.8], 2., 0.0875);
        cues.itd_s = 8. / rate as f32;
        let run = |align: Option<Align>| {
            let mut panner = BinauralPanner::new(rate).unwrap();
            panner.set_cues(&cues, OutputMode::Headphones).unwrap();
            play(&mut panner, &x, |_| align)
        };
        let (old, new) = (run(None), run(Some(Align::full(rate))));
        assert_eq!(run(Some(Align::NONE)), old);
        // The near ear waited two frames, and now it waits half the difference less than both.
        let shift = delay - 4 - 2;
        for (old, new) in old.iter().zip(&new) {
            let same = largest(&old[..old.len() - shift], &new[shift..]);
            assert!(same < 1e-5, "{rate} Hz: {same}");
        }
    }
    assert_eq!(common_delay(48_000), 40);
    assert_eq!(common_delay(96_000), 80);
}

/// Largest step from one sample to the next.
fn step(x: &[f32]) -> f32 {
    x.windows(2).map(|x| (x[1] - x[0]).abs()).fold(0., f32::max)
}

#[test]
fn the_way_to_the_common_delay_and_to_speakers_is_smooth() {
    for (tone, limit) in [(100., 2.), (1_000., 1.5)] {
        let x: Vec<f32> = (0..200 * BLOCK)
            .map(|i| (0.25 * (TAU * tone * i as f64 / f64::from(FS)).sin()) as f32)
            .collect();
        let steady = 0.25 * TAU as f32 * tone as f32 / FS as f32;
        for start in [OutputMode::Headphones, OutputMode::Speakers { width: 1. }] {
            let cues = BinauralCues::toward([0.9, 0., 0.435_889_9], 2., 0.0875);
            let mut panner = BinauralPanner::new(FS).unwrap();
            panner.set_cues(&cues, start).unwrap();
            // On from block 50 to 65, off from 150 to 165.
            let share = |block: usize| {
                let up = ((block as f32 - 50.) / 15.).clamp(0., 1.);
                up - ((block as f32 - 150.) / 15.).clamp(0., 1.)
            };
            let ears = play(&mut panner, &x, |block| {
                Some(Align::toward(
                    [40.; 2],
                    FS,
                    [share(block), share(block + 1)],
                ))
            });
            for ear in &ears {
                let step = step(&ear[BLOCK..]) / steady;
                assert!(step <= limit, "{tone} Hz {start:?}: {step}");
            }
            // To the other output and back beside a field.
            let mut panner = BinauralPanner::new(FS).unwrap();
            panner.set_cues(&cues, start).unwrap();
            let other = match start {
                OutputMode::Headphones => OutputMode::Speakers { width: 1. },
                OutputMode::Speakers { .. } => OutputMode::Headphones,
            };
            let mut ears = [Vec::new(), Vec::new()];
            for (part, mode) in x.chunks(BLOCK * 50).zip([start, other, start, other]) {
                panner.set_cues(&cues, mode).unwrap();
                let heard = play(&mut panner, part, |_| Some(Align::full(FS)));
                for (ear, heard) in ears.iter_mut().zip(heard) {
                    ear.extend(heard);
                }
            }
            for ear in &ears {
                assert!(
                    step(&ear[2 * BLOCK..]) <= limit * steady,
                    "{tone} Hz {start:?}"
                );
                // No dip on the way: every 5 ms are as loud as the quieter of both ends.
                let loud = |x: &[f32]| x.iter().fold(0f32, |a, b| a.max(b.abs()));
                let ends = [&ear[40 * BLOCK..50 * BLOCK], &ear[90 * BLOCK..100 * BLOCK]];
                let quieter = ends.map(loud).into_iter().fold(f32::MAX, f32::min);
                let least = ear[45 * BLOCK..60 * BLOCK].chunks(480).map(loud);
                assert!(least.fold(f32::MAX, f32::min) > 0.89 * quieter);
            }
        }
    }
}
