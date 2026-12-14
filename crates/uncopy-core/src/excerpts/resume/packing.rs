//! Bounded lossless RGB checkpoint packing. Each grid is self-delimiting.
//!
//! The first byte chooses raw, horizontal or temporal prediction. Predicted
//! bytes use wrapping signed differences mapped to unsigned zigzag values.
//! Every 32 residuals carry one width (0, 1, 2, 4 or 8 bits per value).
//! Temporal prediction is confined to this record; no preceding record is
//! needed to reconstruct a window. Raw fallback bounds the representation.

use crate::spatial::GRID_BYTES;
use std::io;

const BLOCK: usize = 32;
const RAW: u8 = 0;
const HORIZONTAL: u8 = 1;
const TEMPORAL: u8 = 2;
const _: () = assert!(GRID_BYTES.is_multiple_of(BLOCK));

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid packed raw checkpoint")
}

fn zigzag(value: u8) -> u8 {
    (value << 1) ^ 0_u8.wrapping_sub(value >> 7)
}

fn unzigzag(value: u8) -> u8 {
    (value >> 1) ^ 0_u8.wrapping_sub(value & 1)
}

fn width(maximum: u8) -> u8 {
    match maximum {
        0 => 0,
        1 => 1,
        2..=3 => 2,
        4..=15 => 4,
        _ => 8,
    }
}

fn encode_grid(grid: &[u8], previous: Option<&[u8]>, out: &mut Vec<u8>) {
    out.clear();
    out.push(if previous.is_some() {
        TEMPORAL
    } else {
        HORIZONTAL
    });
    let mut residual = [0; BLOCK];
    for (block_index, block) in grid.as_chunks::<BLOCK>().0.iter().enumerate() {
        let start = block_index * BLOCK;
        let mut maximum = 0;
        for (i, &value) in block.iter().enumerate() {
            let index = start + i;
            let predictor = match previous {
                Some(previous) => previous[index],
                None if index >= 3 => grid[index - 3],
                None => 0,
            };
            let encoded = zigzag(value.wrapping_sub(predictor));
            residual[i] = encoded;
            maximum = maximum.max(encoded);
        }
        let bits = width(maximum);
        out.push(bits);
        if bits == 8 {
            out.extend_from_slice(&residual);
        } else if bits != 0 {
            let per_byte = 8 / usize::from(bits);
            for group in residual.chunks(per_byte) {
                let mut packed = 0;
                for (i, &value) in group.iter().enumerate() {
                    packed |= value << (i * usize::from(bits));
                }
                out.push(packed);
            }
        }
        // The size only increases. No need to evaluate the rest of a grid
        // once this candidate cannot beat the raw alternative.
        if out.len() >= GRID_BYTES + 1 {
            return;
        }
    }
}

/// Return None if the complete encoding is no smaller than raw bytes.
/// Scratch storage is reused across grids; each candidate is bounded.
pub(super) fn pack(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.is_empty() || !raw.len().is_multiple_of(GRID_BYTES) {
        return None;
    }
    let mut packed = Vec::new();
    let mut horizontal = Vec::with_capacity(GRID_BYTES + BLOCK + 1);
    let mut temporal = Vec::with_capacity(GRID_BYTES + BLOCK + 1);
    let mut previous = None;
    for grid in raw.as_chunks::<GRID_BYTES>().0 {
        encode_grid(grid, None, &mut horizontal);
        if let Some(previous) = previous {
            encode_grid(grid, Some(previous), &mut temporal);
        }
        let best = if previous.is_some() && temporal.len() < horizontal.len() {
            &temporal
        } else {
            &horizontal
        };
        if best.len() < GRID_BYTES + 1 {
            packed.extend_from_slice(best);
        } else {
            packed.push(RAW);
            packed.extend_from_slice(grid);
        }
        previous = Some(grid.as_slice());
        if packed.len() >= raw.len() {
            return None;
        }
    }
    Some(packed)
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> io::Result<&'a [u8]> {
    let (head, tail) = input.split_at_checked(count).ok_or_else(invalid)?;
    *input = tail;
    Ok(head)
}

/// The caller supplies the independently validated window sample count.
/// Never allocate or expand according to a length declared by the payload.
pub(super) fn unpack(mut input: &[u8], count: usize) -> io::Result<Vec<u8>> {
    let expected = count.checked_mul(GRID_BYTES).ok_or_else(invalid)?;
    if count == 0 || input.len() >= expected {
        return Err(invalid());
    }
    let mut output = Vec::with_capacity(expected);
    for frame in 0..count {
        let mode = take(&mut input, 1)?[0];
        if mode == RAW {
            output.extend_from_slice(take(&mut input, GRID_BYTES)?);
            continue;
        }
        if mode != HORIZONTAL && (mode != TEMPORAL || frame == 0) {
            return Err(invalid());
        }
        let start = output.len();
        for _ in 0..GRID_BYTES / BLOCK {
            let bits = take(&mut input, 1)?[0];
            if !matches!(bits, 0 | 1 | 2 | 4 | 8) {
                return Err(invalid());
            }
            let data = take(&mut input, BLOCK * usize::from(bits) / 8)?;
            let mask = ((1_u16 << bits) - 1) as u8;
            for i in 0..BLOCK {
                let value = if bits == 0 {
                    0
                } else {
                    let bit = i * usize::from(bits);
                    (data[bit / 8] >> (bit % 8)) & mask
                };
                let index = output.len();
                let predictor = if mode == TEMPORAL {
                    output[index - GRID_BYTES]
                } else if index >= start + 3 {
                    output[index - 3]
                } else {
                    0
                };
                output.push(predictor.wrapping_add(unzigzag(value)));
            }
        }
    }
    if !input.is_empty() || output.len() != expected {
        return Err(invalid());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_wrapping_signed_differences_roundtrip() {
        for value in 0..=u8::MAX {
            assert_eq!(unzigzag(zigzag(value)), value);
        }
    }

    #[test]
    fn constant_and_changing_grids_roundtrip_exactly() {
        let mut raw = Vec::new();
        for frame in 0..8 {
            for i in 0..GRID_BYTES {
                raw.push((i / 9 + frame * 3) as u8);
            }
        }
        let packed = pack(&raw).unwrap();
        assert!(packed.len() < raw.len() / 2);
        assert_eq!(unpack(&packed, 8).unwrap(), raw);
        let all_black = vec![0; GRID_BYTES * 3];
        let packed = pack(&all_black).unwrap();
        assert!(packed.len() < all_black.len() / 20);
        assert_eq!(unpack(&packed, 3).unwrap(), all_black);
    }

    #[test]
    fn random_grids_use_bounded_raw_fallback() {
        let mut state = 0x1234_5678_u32;
        let random: Vec<_> = (0..GRID_BYTES)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        assert!(pack(&random).is_none());
        let mut mixed = random.clone();
        mixed.extend_from_slice(&random);
        mixed.extend_from_slice(&vec![0; GRID_BYTES]);
        let packed = pack(&mixed).unwrap();
        assert_eq!(packed[0], RAW);
        assert_eq!(unpack(&packed, 3).unwrap(), mixed);
    }

    #[test]
    fn invalid_modes_widths_truncation_and_trailing_bytes_are_rejected() {
        let raw = vec![0; GRID_BYTES];
        let packed = pack(&raw).unwrap();
        for cut in [0, 1, 2, packed.len() - 1] {
            assert!(unpack(&packed[..cut], 1).is_err());
        }
        let mut bad = packed.clone();
        bad[0] = TEMPORAL;
        assert!(unpack(&bad, 1).is_err());
        bad[0] = HORIZONTAL;
        bad[1] = 3;
        assert!(unpack(&bad, 1).is_err());
        bad[0] = 255;
        assert!(unpack(&bad, 1).is_err());
        let mut trailing = packed;
        trailing.push(0);
        assert!(unpack(&trailing, 1).is_err());
        assert!(unpack(&trailing, 0).is_err());
        assert!(unpack(&trailing, usize::MAX).is_err());
    }
}
