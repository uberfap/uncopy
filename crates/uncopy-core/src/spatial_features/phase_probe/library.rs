//! Bounded, opt-in phase search over an explicit list of files.
//! Container duration is only a scheduling hint. Only the original probe's
//! held-out native PTS/pixel/motion verification can return sampled hits.
use super::{Report, TimestampedFrame, compare, decode_phase_target, decode_target_window};
use crate::excerpts::{ContentIdentity, content_identity, probe_duration};
use std::{collections::BTreeSet, io, path::PathBuf};

pub const MAX_FILES: usize = 32;
pub const MAX_PAIRS: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    ShortQuery,
    LongTarget,
    OutsideProfile,
    UnknownDuration,
}
#[derive(Debug)]
pub struct Source {
    pub path: PathBuf,
    pub duration_hint: Option<f64>,
    pub role: Role,
    pub preparation_error: Option<String>,
    /// BLAKE3 of the complete source, present only for revalidated inputs.
    pub digest: Option<String>,
    pub frames: usize,
}

#[derive(Debug)]
pub struct Pair {
    /// Indices into Report.sources; the query is always first.
    pub sources: [usize; 2],
    pub result: Option<Report>,
    pub status: &'static str,
}

#[derive(Debug, Default)]
pub struct Work {
    pub metadata_probes: usize,
    pub hash_attempts: usize,
    pub completed_hash_bytes: u64,
    pub query_decode_attempts: usize,
    pub target_decode_attempts: usize,
    pub checked_pairs: usize,
    pub checked_hypotheses: usize,
}
#[derive(Debug)]
pub struct Survey {
    pub sources: Vec<Source>,
    /// One row for every eligible pair, including budget-skipped pairs.
    pub pairs: Vec<Pair>,
    pub work: Work,
}

fn role(duration: f64) -> Role {
    // The pair verifier tests the observed 2..8 second *frame span*, not
    // this imprecise format duration. Allow one sparse tick of slack.
    if (2.0..=8.25).contains(&duration) {
        Role::ShortQuery
    } else if duration > 8.25 {
        Role::LongTarget
    } else {
        Role::OutsideProfile
    }
}

fn plan(roles: &[Role]) -> Vec<[usize; 2]> {
    let of = |r| {
        roles
            .iter()
            .enumerate()
            .filter_map(move |(i, &v)| (v == r).then_some(i))
            .collect::<Vec<_>>()
    };
    let q = of(Role::ShortQuery);
    let t = of(Role::LongTarget);
    let mut pairs = Vec::new();
    for round in 0..t.len() {
        for (i, &query) in q.iter().enumerate() {
            pairs.push([query, t[(round + i) % t.len()]]);
        }
    }
    pairs
}

fn full_hash(path: &std::path::Path, work: &mut Work) -> io::Result<ContentIdentity> {
    work.hash_attempts += 1;
    let id = content_identity(path)?;
    work.completed_hash_bytes = work
        .completed_hash_bytes
        .checked_add(id.byte_len())
        .ok_or_else(|| io::Error::other("phase library hash byte count overflow"))?;
    Ok(id)
}

/// Inspect at most 32 explicit local regular files. --max-pairs=0 plans
/// without full-file hashing or video decode. Each admitted source is
/// decoded at most once in its role; at most 256 64px rasters per source.
/// No persistent state, directory recursion, ordinary cache or report changes.
pub fn discover(paths: &[PathBuf], max_pairs: usize) -> io::Result<Survey> {
    if !(2..=MAX_FILES).contains(&paths.len()) || max_pairs > MAX_PAIRS {
        return Err(io::Error::other(
            "phase library requires 2..32 files and a pair budget of 0..64",
        ));
    }
    let mut ordered = BTreeSet::new();
    for path in paths {
        let path = path.canonicalize()?;
        if !path.is_file() || path.to_str().is_none() {
            return Err(io::Error::other(
                "expected an explicit regular file with a UTF-8 path",
            ));
        }
        if !ordered.insert(path) {
            return Err(io::Error::other("duplicate canonical input path"));
        }
    }
    let mut work = Work::default();
    let mut sources: Vec<_> = ordered
        .into_iter()
        .map(|path| {
            work.metadata_probes += 1;
            let (duration_hint, role, error) = match probe_duration(&path) {
                Ok(d) => (Some(d), role(d), None),
                Err(e) => (None, Role::UnknownDuration, Some(e.to_string())),
            };
            Source {
                path,
                duration_hint,
                role,
                preparation_error: error,
                frames: 0,
                digest: None,
            }
        })
        .collect();
    let ordered_pairs = plan(&sources.iter().map(|s| s.role).collect::<Vec<_>>());
    let selected: BTreeSet<_> = ordered_pairs
        .iter()
        .take(max_pairs)
        .flatten()
        .copied()
        .collect();
    let mut frames: Vec<Option<Vec<TimestampedFrame>>> = (0..sources.len()).map(|_| None).collect();
    let mut ids = vec![None; sources.len()];
    for &i in &selected {
        let source = &mut sources[i];
        let attempt = (|| {
            let id = full_hash(&source.path, &mut work)?;
            let decoded = match source.role {
                Role::ShortQuery => {
                    work.query_decode_attempts += 1;
                    decode_target_window(&source.path, 0., 256, 64)?
                }
                Role::LongTarget => {
                    work.target_decode_attempts += 1;
                    decode_phase_target(&source.path, 0.)?
                }
                _ => unreachable!(),
            };
            Ok::<_, io::Error>((id, decoded))
        })();
        match attempt {
            Ok((id, decoded)) => {
                source.frames = decoded.len();
                frames[i] = Some(decoded);
                ids[i] = Some(id);
            }
            Err(e) => source.preparation_error = Some(e.to_string()),
        }
    }
    let mut pairs = Vec::new();
    for (number, ix @ [q, t]) in ordered_pairs.into_iter().enumerate() {
        let (result, status) = if number >= max_pairs {
            (None, "pair_budget_skipped")
        } else if let (Some(qf), Some(tf)) = (&frames[q], &frames[t]) {
            work.checked_pairs += 1;
            let r = compare(qf, tf)?;
            work.checked_hypotheses += r.checked_hypotheses;
            let status = r.status;
            (Some(r), status)
        } else {
            (None, "source_unavailable")
        };
        pairs.push(Pair {
            sources: ix,
            result,
            status,
        });
    }
    // Never emit evidence for changed/unreadable content. A bad source
    // doesn't invalidate independently rechecked pairs that didn't use it.
    for i in selected {
        let Some(id) = ids[i] else { continue };
        match full_hash(&sources[i].path, &mut work) {
            Ok(after) if after == id => {
                sources[i].digest =
                    Some(blake3::Hash::from_bytes(id.hash_key()).to_hex().to_string())
            }
            other => {
                sources[i].preparation_error = Some(other.err().map_or_else(
                    || "source changed during phase survey".to_owned(),
                    |e| e.to_string(),
                ));
                for pair in pairs
                    .iter_mut()
                    .filter(|p| p.sources.contains(&i) && p.result.is_some())
                {
                    pair.status = "source_revalidation_failed";
                    pair.result = None;
                }
            }
        }
    }
    Ok(Survey {
        sources,
        pairs,
        work,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn balanced_schedule_is_rectangular_without_duplicates() {
        for nq in 0..=9 {
            for nt in 0..=7 {
                let mut roles = vec![Role::ShortQuery; nq];
                roles.extend(vec![Role::LongTarget; nt]);
                roles.extend([Role::OutsideProfile, Role::UnknownDuration]);
                let p = plan(&roles);
                assert_eq!(p.len(), nq * nt);
                assert_eq!(p.iter().collect::<BTreeSet<_>>().len(), p.len());
                for (i, &[q, t]) in p.iter().enumerate() {
                    assert_eq!(q, i % nq);
                    assert!((nq..nq + nt).contains(&t));
                }
            }
        }
    }
}
