//! `klang-bake hrtf`: turns a SOFA file into a table for the soundfield decoder (SPEC 04 section
//! 2.7).
//!
//! A `.klhr` file is a header of 64 bytes and the coefficients behind it, all little-endian:
//!
//! | Bytes | Content |
//! |---|---|
//! | 0 to 3 | `KLHR` |
//! | 4 to 7 | format, 1 |
//! | 8 to 31 | sample rate, order, taps, flags (`u32`), latency in frames, head radius in metres (`f32`) as in `KlangHrtfTableDesc` |
//! | 32 to 63 | SHA-256 of the source file |
//! | 64 on | `f32` by ear, ACN channel and tap |

mod fit;
mod sofa;
#[cfg(test)]
mod tests;

use crate::Failure;
use klang_spatial::hrtf::Filters;
use klang_spatial::soundfield::MAX_ORDER;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

/// Arguments of the command, as the help prints them.
pub const USAGE: &str = "hrtf IN.sofa OUT.klhr [--order 2] [--rate 48000] [--taps 128]";

const MAGIC: [u8; 4] = *b"KLHR";
const FORMAT: u32 = 1;
/// Bytes in front of the coefficients.
pub const HEADER: usize = 64;
/// `KLANG_HRTF_FLAG_SYMMETRIC`.
const SYMMETRIC: u32 = 1;
/// `KLANG_MAX_HRTF_TAPS`.
const MOST_TAPS: u32 = 256;

#[derive(Debug, PartialEq)]
struct Options {
    input: PathBuf,
    output: PathBuf,
    order: u32,
    rate: u32,
    taps: u32,
}

fn failed(message: impl Into<String>) -> Failure {
    Failure::Failed(message.into())
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, Failure> {
        let wrong = |message: String| Err(Failure::Usage(message));
        let mut paths = Vec::new();
        let (mut order, mut rate, mut taps) = (2, 48_000, None);
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if !arg.starts_with("--") {
                paths.push(PathBuf::from(arg));
                continue;
            }
            if !["--order", "--rate", "--taps"].contains(&arg.as_str()) {
                return wrong(format!("unknown option {arg}"));
            }
            let Some(value) = args.next().and_then(|value| value.parse::<u32>().ok()) else {
                return wrong(format!("{arg} needs a whole number"));
            };
            match arg.as_str() {
                "--order" => order = value,
                "--rate" => rate = value,
                _ => taps = Some(value),
            }
        }
        let Ok([input, output]) = <[PathBuf; 2]>::try_from(paths) else {
            return wrong("hrtf takes one SOFA file and one output file".to_owned());
        };
        if !(1..=MAX_ORDER).contains(&order) {
            return wrong(format!("the order is 1 or {MAX_ORDER}, not {order}"));
        }
        if !(22_050..=192_000).contains(&rate) {
            return wrong(format!(
                "the engine runs at 22050 to 192000 Hz, not at {rate}"
            ));
        }
        // As long as 128 taps at 48 kHz, if a table may be that long.
        let fitting = (rate * 128).div_ceil(48_000).next_multiple_of(16);
        let taps = taps.unwrap_or(fitting.min(MOST_TAPS));
        if !(16..=MOST_TAPS).contains(&taps) || !taps.is_multiple_of(16) {
            return wrong(format!(
                "taps go from 16 to {MOST_TAPS} in steps of 16, not {taps}"
            ));
        }
        if input == output {
            return wrong("the output would replace the SOFA file".to_owned());
        }
        Ok(Self {
            input,
            output,
            order,
            rate,
            taps,
        })
    }
}

/// `args` starts behind the name of the command.
pub fn run(args: &[String]) -> Result<(), Failure> {
    let options = Options::parse(args)?;
    let source = fs::read(&options.input)
        .map_err(|error| failed(format!("cannot read {}: {error}", options.input.display())))?;
    let measured = sofa::read(&source, options.rate)?;
    let (filters, report) = fit::filters(&measured, options.order, options.taps as usize)?;
    write(
        &options.output,
        &encode(&filters, options.rate, Sha256::digest(&source).into()),
    )?;
    println!("{}: {report}", options.output.display());
    Ok(())
}

/// The bytes of a `.klhr` file.
fn encode(filters: &Filters, rate: u32, source: [u8; 32]) -> Vec<u8> {
    let flags = if filters.symmetric { SYMMETRIC } else { 0 };
    let numbers = [FORMAT, rate, filters.order, filters.taps as u32, flags];
    let mut bytes = Vec::with_capacity(HEADER + 4 * filters.coefficients.len());
    bytes.extend(MAGIC);
    bytes.extend(numbers.iter().flat_map(|x| x.to_le_bytes()));
    bytes.extend(filters.latency_frames.to_le_bytes());
    bytes.extend(filters.head_radius_m.to_le_bytes());
    bytes.extend(source);
    bytes.extend(filters.coefficients.iter().flat_map(|x| x.to_le_bytes()));
    bytes
}

/// Writes all of the file or nothing: an importer may look at it any time.
fn write(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.tmp", std::process::id()));
    let done = fs::write(&beside, bytes).and_then(|()| fs::rename(&beside, path));
    done.map_err(|error| {
        // It may not even exist.
        let _ = fs::remove_file(&beside);
        failed(format!("cannot write {}: {error}", path.display()))
    })
}
