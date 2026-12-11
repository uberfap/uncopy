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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::excerpts::BYTES;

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
