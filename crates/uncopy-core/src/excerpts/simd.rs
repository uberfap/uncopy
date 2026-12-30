//! Exact unsigned-byte RGB sum of absolute differences.
use super::Frame;

#[cfg(any(test, not(target_arch = "x86_64")))]
fn scalar(a: &Frame, b: &Frame) -> u32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| u32::from(x.abs_diff(*y)))
        .sum()
}

pub(super) fn distance(a: &Frame, b: &Frame) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: runtime AVX2 detection; both arrays have 768 bytes.
            unsafe { avx2(a, b) }
        } else {
            // SAFETY: SSE2 is guaranteed by the x86-64 architecture.
            unsafe { sse2(a, b) }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    scalar(a, b)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn avx2(a: &Frame, b: &Frame) -> u32 {
    use std::arch::x86_64::*;
    let mut total = _mm256_setzero_si256();
    for (x, y) in a.as_chunks::<32>().0.iter().zip(b.as_chunks::<32>().0) {
        // SAFETY: each slice contains 32 bytes; unaligned loads are allowed.
        let (x, y) = unsafe {
            (
                _mm256_loadu_si256(x.as_ptr().cast()),
                _mm256_loadu_si256(y.as_ptr().cast()),
            )
        };
        total = _mm256_add_epi64(total, _mm256_sad_epu8(x, y));
    }
    let mut lanes = [0_u64; 4];
    // SAFETY: destination has exactly 32 bytes.
    unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast(), total) };
    lanes.into_iter().sum::<u64>() as u32
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn sse2(a: &Frame, b: &Frame) -> u32 {
    use std::arch::x86_64::*;
    let mut total = _mm_setzero_si128();
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        // SAFETY: each slice contains 16 bytes; unaligned loads are allowed.
        let (x, y) = unsafe {
            (
                _mm_loadu_si128(x.as_ptr().cast()),
                _mm_loadu_si128(y.as_ptr().cast()),
            )
        };
        total = _mm_add_epi64(total, _mm_sad_epu8(x, y));
    }
    let mut lanes = [0_u64; 2];
    // SAFETY: destination has exactly 16 bytes.
    unsafe { _mm_storeu_si128(lanes.as_mut_ptr().cast(), total) };
    lanes.into_iter().sum::<u64>() as u32
}

// Signed per-channel changes over two consecutive aligned frame pairs.
// A single transition has <= 510*768 units of activity or residual; each
// sum therefore fits u32. Widen unsigned bytes before subtraction so the
// signed changes (and their difference) never wrap.
#[cfg(any(test, not(target_arch = "x86_64")))]
fn signed_motion_scalar(a0: &Frame, a1: &Frame, b0: &Frame, b1: &Frame) -> (u32, u32) {
    let (mut activity, mut residual) = (0_u32, 0_u32);
    for (((&a0, &a1), &b0), &b1) in a0.iter().zip(a1).zip(b0).zip(b1) {
        let a = i16::from(a1) - i16::from(a0);
        let b = i16::from(b1) - i16::from(b0);
        activity += u32::from(a.unsigned_abs()) + u32::from(b.unsigned_abs());
        residual += u32::from((a - b).unsigned_abs());
    }
    (activity, residual)
}

pub(super) fn signed_motion(a0: &Frame, a1: &Frame, b0: &Frame, b1: &Frame) -> (u32, u32) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: feature checked and all four arrays have 768 bytes.
            unsafe { signed_motion_avx2(a0, a1, b0, b1) }
        } else {
            // SAFETY: SSE2 is guaranteed by x86_64, exact array lengths.
            unsafe { signed_motion_sse2(a0, a1, b0, b1) }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    signed_motion_scalar(a0, a1, b0, b1)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn signed_motion_avx2(a0: &Frame, a1: &Frame, b0: &Frame, b1: &Frame) -> (u32, u32) {
    use std::arch::x86_64::*;
    let mut activity = _mm256_setzero_si256();
    let mut residual = _mm256_setzero_si256();
    let ones = _mm256_set1_epi16(1);
    for (((a0, a1), b0), b1) in a0
        .as_chunks::<16>()
        .0
        .iter()
        .zip(a1.as_chunks::<16>().0)
        .zip(b0.as_chunks::<16>().0)
        .zip(b1.as_chunks::<16>().0)
    {
        // SAFETY: unaligned loads of exactly one 16-byte chunk.
        let (a0, a1, b0, b1) = unsafe {
            (
                _mm256_cvtepu8_epi16(_mm_loadu_si128(a0.as_ptr().cast())),
                _mm256_cvtepu8_epi16(_mm_loadu_si128(a1.as_ptr().cast())),
                _mm256_cvtepu8_epi16(_mm_loadu_si128(b0.as_ptr().cast())),
                _mm256_cvtepu8_epi16(_mm_loadu_si128(b1.as_ptr().cast())),
            )
        };
        let a = _mm256_sub_epi16(a1, a0);
        let b = _mm256_sub_epi16(b1, b0);
        let sum = _mm256_add_epi16(_mm256_abs_epi16(a), _mm256_abs_epi16(b));
        let difference = _mm256_abs_epi16(_mm256_sub_epi16(a, b));
        activity = _mm256_add_epi32(activity, _mm256_madd_epi16(sum, ones));
        residual = _mm256_add_epi32(residual, _mm256_madd_epi16(difference, ones));
    }
    let mut a = [0_u32; 8];
    let mut r = [0_u32; 8];
    // SAFETY: each output holds exactly one 256-bit vector.
    unsafe {
        _mm256_storeu_si256(a.as_mut_ptr().cast(), activity);
        _mm256_storeu_si256(r.as_mut_ptr().cast(), residual);
    }
    (a.into_iter().sum(), r.into_iter().sum())
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn signed_motion_sse2(a0: &Frame, a1: &Frame, b0: &Frame, b1: &Frame) -> (u32, u32) {
    use std::arch::x86_64::*;
    let zero = _mm_setzero_si128();
    let ones = _mm_set1_epi16(1);
    let mut activity = zero;
    let mut residual = zero;
    let abs = |v| _mm_max_epi16(v, _mm_sub_epi16(zero, v));
    for (((a0, a1), b0), b1) in a0
        .as_chunks::<16>()
        .0
        .iter()
        .zip(a1.as_chunks::<16>().0)
        .zip(b0.as_chunks::<16>().0)
        .zip(b1.as_chunks::<16>().0)
    {
        // SAFETY: unaligned loads of exactly one 16-byte chunk.
        let (a0, a1, b0, b1) = unsafe {
            (
                _mm_loadu_si128(a0.as_ptr().cast()),
                _mm_loadu_si128(a1.as_ptr().cast()),
                _mm_loadu_si128(b0.as_ptr().cast()),
                _mm_loadu_si128(b1.as_ptr().cast()),
            )
        };
        for (a0, a1, b0, b1) in [
            (
                _mm_unpacklo_epi8(a0, zero),
                _mm_unpacklo_epi8(a1, zero),
                _mm_unpacklo_epi8(b0, zero),
                _mm_unpacklo_epi8(b1, zero),
            ),
            (
                _mm_unpackhi_epi8(a0, zero),
                _mm_unpackhi_epi8(a1, zero),
                _mm_unpackhi_epi8(b0, zero),
                _mm_unpackhi_epi8(b1, zero),
            ),
        ] {
            let a = _mm_sub_epi16(a1, a0);
            let b = _mm_sub_epi16(b1, b0);
            let sum = _mm_add_epi16(abs(a), abs(b));
            let difference = abs(_mm_sub_epi16(a, b));
            activity = _mm_add_epi32(activity, _mm_madd_epi16(sum, ones));
            residual = _mm_add_epi32(residual, _mm_madd_epi16(difference, ones));
        }
    }
    let mut a = [0_u32; 4];
    let mut r = [0_u32; 4];
    // SAFETY: each output holds exactly one 128-bit vector.
    unsafe {
        _mm_storeu_si128(a.as_mut_ptr().cast(), activity);
        _mm_storeu_si128(r.as_mut_ptr().cast(), residual);
    }
    (a.into_iter().sum(), r.into_iter().sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::excerpts::BYTES;

    #[test]
    fn signed_motion_kernels_match_exact_scalar_extremes_and_random_frames() {
        let all_zero = [0; BYTES];
        let all_high = [255; BYTES];
        assert_eq!(
            signed_motion(&all_zero, &all_high, &all_high, &all_zero),
            (510 * BYTES as u32, 510 * BYTES as u32)
        );
        assert_eq!(
            signed_motion(&all_zero, &all_high, &all_zero, &all_high),
            (510 * BYTES as u32, 0)
        );
        assert_eq!(
            signed_motion(&all_zero, &all_zero, &all_zero, &all_zero),
            (0, 0)
        );
        let mut state = 0x71a1b2c3_u32;
        let mut frame = || {
            std::array::from_fn(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
        };
        for _ in 0..1024 {
            let (a0, a1, b0, b1) = (frame(), frame(), frame(), frame());
            let expected = signed_motion_scalar(&a0, &a1, &b0, &b1);
            assert_eq!(signed_motion(&a0, &a1, &b0, &b1), expected);
            #[cfg(target_arch = "x86_64")]
            {
                assert_eq!(unsafe { signed_motion_sse2(&a0, &a1, &b0, &b1) }, expected);
                if std::arch::is_x86_feature_detected!("avx2") {
                    assert_eq!(unsafe { signed_motion_avx2(&a0, &a1, &b0, &b1) }, expected);
                }
            }
        }
    }

    #[test]
    fn exact_distance_matches_scalar_for_extremes_and_random_frames() {
        assert_eq!(distance(&[0; BYTES], &[255; BYTES]), 255 * BYTES as u32);
        let mut state = 0x1234_5678_u32;
        let mut frame = || {
            std::array::from_fn(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
        };
        for _ in 0..512 {
            let a = frame();
            let b = frame();
            assert_eq!(distance(&a, &b), scalar(&a, &b));
            #[cfg(target_arch = "x86_64")]
            {
                assert_eq!(unsafe { sse2(&a, &b) }, scalar(&a, &b));
                if std::arch::is_x86_feature_detected!("avx2") {
                    assert_eq!(unsafe { avx2(&a, &b) }, scalar(&a, &b));
                }
            }
        }
    }
}
