//! Reads what a table needs from a SOFA file (AES69).

use super::failed;
use crate::Failure;
use klang_spatial::soundfield::Vec3;
use sofar::reader::{Hrtf, OpenOptions};

/// No head has responses that are longer, and no file needs so much memory.
const LONGEST: u32 = 65_536;

/// Impulse responses of both ears of one head.
#[derive(Clone, Debug)]
pub struct Measured {
    pub sample_rate: u32,
    /// Where the sound came from, in metres from the head: right, up, forward.
    pub places: Vec<Vec3>,
    /// Left and right ear per place.
    pub responses: Vec<[Vec<f32>; 2]>,
    /// Frames that belong in front of them.
    pub delays: Vec<[f32; 2]>,
}

/// Vectors of an array in metres. SOFA has X in front, Y on the left and Z on top.
fn vectors(values: &[f32]) -> impl Iterator<Item = Vec3> {
    let threes = values.as_chunks::<3>().0.iter();
    threes.map(|[front, left, top]| [-left, *top, *front])
}

/// Whether an optional vector points along `axis`.
fn points(values: &[f32], axis: Vec3) -> bool {
    vectors(values).next().is_none_or(|v| {
        let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let along: f32 = v.iter().zip(axis).map(|(a, b)| a * b).sum();
        along > 0.999 * length && length > 0.
    })
}

fn accept(file: &Hrtf) -> Result<(), Failure> {
    let convention = file.get_attribute("SOFAConventions").unwrap_or("nothing");
    if convention != "SimpleFreeFieldHRIR" {
        return Err(failed(format!(
            "the file follows {convention}, and only SimpleFreeFieldHRIR can be imported"
        )));
    }
    if file.get_attribute("DataType").is_some_and(|t| t != "FIR") {
        return Err(failed("the file has no impulse responses (DataType FIR)"));
    }
    if file.r() != 2 {
        return Err(failed(format!(
            "the file has {} receivers instead of two ears",
            file.r()
        )));
    }
    if file.n() > LONGEST {
        return Err(failed(format!(
            "responses of {} samples are too long",
            file.n()
        )));
    }
    let rate = file.sample_rate();
    if !(8_000. ..=768_000.).contains(&rate) {
        return Err(failed(format!("the file has a sample rate of {rate} Hz")));
    }
    Ok(())
}

/// Reads a file and brings it to `rate`.
pub fn read(bytes: &[u8], rate: u32) -> Result<Measured, Failure> {
    let bad = |error: &dyn std::fmt::Display| failed(format!("not a SOFA file: {error}"));
    // The sample rate decides about memory, so it is looked at first.
    accept(&Hrtf::from_bytes(bytes).map_err(|error| bad(&error))?)?;
    let mut options = OpenOptions::new();
    let options = options.sample_rate(rate as f32).normalized(false);
    let file = options.open_data(bytes).map_err(|error| bad(&error))?;
    let file = file.hrtf();

    let (count, length) = (file.m() as usize, file.n() as usize);
    let responses = file.data_ir.values.as_slice();
    if length == 0 || responses.len() != count * 2 * length {
        return Err(failed(
            "the number of samples does not fit the dimensions of the file",
        ));
    }
    if file.source_position.len() != count * 3 {
        return Err(failed(
            "the file does not say for every response where the sound came from",
        ));
    }
    let front = points(&file.listener_view.values, [0., 0., 1.]);
    if !front || !points(&file.listener_up.values, [0., 1., 0.]) {
        return Err(failed("the head has to look along +X with +Z on top"));
    }
    let delays = match file.data_delay.values.as_slice() {
        [] => vec![[0.; 2]; count],
        [left, right] => vec![[*left, *right]; count],
        all if all.len() == 2 * count => all.as_chunks::<2>().0.to_vec(),
        _ => return Err(failed("the number of delays does not fit the file")),
    };
    let numbers = responses.iter().chain(&file.source_position.values);
    if !numbers.chain(delays.as_flattened()).all(|x| x.is_finite())
        || delays
            .as_flattened()
            .iter()
            .any(|x| x.abs() > LONGEST as f32)
    {
        return Err(failed("the file has numbers that make no sense"));
    }

    let head = vectors(&file.listener_position.values).next();
    let head = head.unwrap_or_default();
    let places = vectors(&file.source_position.values);
    let places = places.map(|place| std::array::from_fn(|i| place[i] - head[i]));
    let mut measured = Measured {
        sample_rate: rate,
        places: places.collect(),
        responses: responses
            .chunks_exact(2 * length)
            .map(|both| {
                let (left, right) = both.split_at(length);
                [left.to_vec(), right.to_vec()]
            })
            .collect(),
        delays,
    };
    // Mostly the left ear comes first, but only the file knows.
    let ears: Vec<Vec3> = vectors(&file.receiver_position.values).collect();
    if matches!(ears.as_slice(), [[first, ..], [second, ..], ..] if first > second) {
        measured
            .responses
            .iter_mut()
            .for_each(|ears| ears.reverse());
        measured.delays.iter_mut().for_each(|ears| ears.reverse());
    }
    Ok(measured)
}
