//! Additive unified pair JSON. Legacy evidence documents are nested without
//! rewriting their matching records or indices. Do not treat this as a loss verdict.
use crate::reporting;

mod spatial;
use serde_json::{Value, json};
use std::{
    io::{self, BufWriter, Write},
    path::Path,
};
use uncopy_core::{
    ScanIssue,
    analysis::Analysis,
    audio_tracks::{self, Equality, Finding, Outcome},
    coverage::{Coverage, Status},
    pair_analysis::{ByteEvidence, Scope},
    tracks::{Inventory, Kind},
};

fn path_text(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| io::Error::other("pair report requires lossless UTF-8 paths"))
}

fn scope(value: Scope) -> &'static str {
    match value {
        Scope::NotAnalyzed => "not_requested",
        Scope::Unknown => "scope_unknown",
        Scope::Incomplete => "incomplete",
        Scope::ReportedProfile => "reported_profile",
    }
}

fn coverage(value: &Coverage, analysis_scope: Scope) -> Value {
    json!({
        "scope": scope(analysis_scope),
        "duration_seconds": value.duration_seconds,
        "observed_seconds": value.observed_seconds(),
        "ambiguous_seconds": value.ambiguous_seconds(),
        "unconfirmed_seconds": value.unconfirmed_seconds(),
        "observed_fraction": value.observed_fraction(),
        "spans": value.spans.iter().map(|span| json!({
            "start_seconds": span.range.start(),
            "end_seconds": span.range.end(),
            "status": match span.status {
                Status::Unconfirmed => "unconfirmed",
                Status::Observed => "observed",
                Status::Ambiguous => "ambiguous",
            },
            "evidence_indices": span.evidence_indices,
        })).collect::<Vec<_>>(),
    })
}

fn issues(values: &[ScanIssue]) -> io::Result<Vec<Value>> {
    values
        .iter()
        .map(|issue| {
            Ok(json!({
                "path": path_text(&issue.path)?,
                "error": issue.error.to_string(),
            }))
        })
        .collect()
}

fn inventory(value: Option<&io::Result<Inventory>>) -> Value {
    match value {
        None => json!({"status": "not_requested"}),
        Some(Err(error)) => json!({"status": "unavailable", "error": error.to_string()}),
        Some(Ok(report)) => json!({
            "status": "reported_profile",
            "streams": report.streams().iter().map(|s| json!({
                "index": s.index,
                "kind": match s.kind {
                    Kind::Video => "video",
                    Kind::Audio => "audio",
                    Kind::Subtitle => "subtitle",
                    Kind::Attachment => "attachment",
                    Kind::Data => "data",
                    Kind::Unknown => "unknown",
                },
                "codec": s.codec,
                "duration_seconds": s.duration_seconds,
                "attached_picture": s.attached_picture,
                "sample_rate": s.sample_rate,
                "channels": s.channels,
                "channel_layout": s.channel_layout,
            })).collect::<Vec<_>>(),
        }),
    }
}

fn equality(value: Equality) -> &'static str {
    match value {
        Equality::SamplesAndReportedLayout => "samples_and_reported_layout",
        Equality::SamplesLayoutUnknown => "samples_layout_unknown",
    }
}

fn audio_finding(value: Finding) -> Value {
    match value {
        Finding::EqualSamples(matches) => json!({
            "status": "equal_samples",
            "counterparts": matches.into_iter().map(|(index, kind)| {
                json!({"index": index, "equality": equality(kind)})
            }).collect::<Vec<_>>(),
        }),
        Finding::NoEqualSamplesReported => json!({"status": "no_equal_samples_reported"}),
        Finding::NoAudioStreamReported => json!({"status": "no_audio_stream_reported"}),
        Finding::Incomplete => json!({"status": "incomplete"}),
    }
}

fn audio_side(
    tracks: &[audio_tracks::Track],
    findings: Vec<audio_tracks::DirectionalFinding>,
) -> Vec<Value> {
    tracks
        .iter()
        .zip(findings)
        .map(|(track, finding)| {
            let decode = match &track.outcome {
                Outcome::Decoded(d) => json!({
                    "status": "decoded",
                    "sha256": d.sha256,
                    "sample_rate": d.sample_rate,
                    "channels": d.channels,
                    "channel_layout": d.channel_layout,
                }),
                Outcome::UnsupportedMetadata => json!({"status": "unsupported_metadata"}),
                Outcome::BudgetSkipped => json!({"status": "budget_skipped"}),
                Outcome::Failed(error) => json!({"status": "failed", "error": error}),
            };
            json!({"index": track.index, "decode": decode, "finding": audio_finding(finding.finding)})
        })
        .collect()
}

fn audio_tracks(report: &Analysis) -> Value {
    match report.audio_tracks() {
        None => json!({"status": "not_requested"}),
        Some(Err(error)) => json!({
            "status": "unavailable",
            "limit_per_side": report.audio_track_limit(),
            "error": error.to_string(),
        }),
        Some(Ok(audio)) => {
            let complete = audio
                .left
                .iter()
                .chain(&audio.right)
                .all(|track| matches!(track.outcome, Outcome::Decoded(_)));
            json!({
                "status": if complete { "reported_profile" } else { "incomplete" },
                "limit_per_side": report.audio_track_limit(),
                "profile": "native_rate_channels_f64le_sha256",
                "left": audio_side(&audio.left, audio.left_findings()),
                "right": audio_side(&audio.right, audio.right_findings()),
                "matches": audio.matches.iter().map(|m| json!({
                    "left_index": m.left_index,
                    "right_index": m.right_index,
                    "equality": equality(m.equality),
                })).collect::<Vec<_>>(),
            })
        }
    }
}

fn legacy_json(write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> io::Result<Value> {
    let mut bytes = Vec::new();
    write(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn track_findings(report: &Analysis) -> Value {
    use uncopy_core::track_analysis::Finding;
    match report.track_comparison() {
        Ok(None) => json!({"status": "not_requested"}),
        Err(error) => json!({"status": "unavailable", "error": error.to_string()}),
        Ok(Some(comparison)) => {
            let side = |findings: Vec<uncopy_core::track_analysis::TrackFinding<'_>>| {
                findings
                    .into_iter()
                    .map(|entry| {
                        let finding = match entry.finding {
                            Finding::SameFileContent => json!({"status": "same_file_content"}),
                            Finding::NoSameKindStreamReported => {
                                json!({"status": "no_same_kind_stream_reported"})
                            }
                            Finding::CounterpartsUnverified(indices) => json!({
                                "status": "counterparts_unverified", "indices": indices,
                            }),
                            Finding::UnknownKind => json!({"status": "unknown_kind"}),
                        };
                        json!({"index": entry.stream.index, "finding": finding})
                    })
                    .collect::<Vec<_>>()
            };
            json!({
                "status": "reported_profile",
                "same_file_content": comparison.same_file_content,
                "left": side(comparison.left),
                "right": side(comparison.right),
            })
        }
    }
}

fn document(report: &Analysis) -> io::Result<Value> {
    let pair = report.pair()?;
    let (a, b) = report.digests();
    let (left_bytes, right_bytes) = report.byte_lengths();
    let byte_evidence = match pair.bytes {
        ByteEvidence::NotAnalyzed => json!({"status": "not_requested"}),
        ByteEvidence::NoGroupReported => json!({"status": "no_group_reported"}),
        ByteEvidence::Incomplete => json!({"status": "incomplete"}),
        ByteEvidence::IdenticalGroup {
            group_index,
            size_bytes,
            distinct_files,
        } => json!({
            "status": "identical_group", "group_index": group_index,
            "size_bytes": size_bytes, "distinct_files": distinct_files,
        }),
    };
    let exact = match report.exact() {
        None => json!({"status": "not_requested"}),
        Some(r) => {
            let groups = r.groups.iter().map(|group| {
                let paths = group.paths.iter().map(|p| path_text(p)).collect::<io::Result<Vec<_>>>()?;
                Ok(json!({"paths": paths, "size_bytes": group.size_bytes, "distinct_files": group.distinct_files}))
            }).collect::<io::Result<Vec<_>>>()?;
            json!({
                "status": if r.issues.is_empty() { "reported_profile" } else { "incomplete" },
                "evidence": byte_evidence,
                "groups": groups,
                "issues": issues(&r.issues)?,
            })
        }
    };
    let visual = match report.visual() {
        None => json!({"status": "not_requested"}),
        Some(r) => {
            reporting::validate_report_paths(r)?;
            let review = pair.visual_review();
            json!({
                "status": if pair.left.visual_scope == Scope::Incomplete || pair.right.visual_scope == Scope::Incomplete { "incomplete" } else if pair.left.visual_scope == Scope::Unknown || pair.right.visual_scope == Scope::Unknown { "scope_unknown" } else { "reported_profile" },
                "review": {
                    "profile": "original_rank_partition_v1",
                    "priority_indices": review.priority,
                    "competing_indices": review.competing,
                    "unranked_indices": review.unranked,
                    "coverage_uses_all_records": true,
                },
                "execution": {
                    "workers": r.metrics.jobs,
                    "decode_workers": r.metrics.decode_jobs,
                    "decoder_threads": r.metrics.decoder.effective_decoder_threads(),
                    "stream_grids": r.metrics.decoder.stream_grids,
                    "hardware_requested": r.metrics.decoder.hardware.profile(),
                    "scale_first": r.metrics.decoder.scale_first,
                    "recover_partial": r.metrics.decoder.recover_partial,
                    "cache": r.cache.as_ref().map(|cache| json!({
                        "validation": "strict",
                        "hits": cache.hits,
                        "misses": cache.misses,
                        "writes": cache.writes,
                        "decode_attempts": cache.decode_attempts,
                        "warnings": cache.warnings.len(),
                    })),
                },
                "boundary_support": {
                    "profile": "sample_timestamps_v1",
                    "continuous_coverage_verified": false,
                    "records": pair.visual_evidence.iter().map(|m| {
                        let [left, right] = crate::pair_boundaries::extents(m.record, m.swapped);
                        json!({
                            "index": m.index,
                            "left": crate::pair_boundaries::extent_json(left),
                            "right": crate::pair_boundaries::extent_json(right),
                        })
                    }).collect::<Vec<_>>(),
                },
                "direct_records": pair.visual_evidence.iter().map(|m| json!({
                    "index": m.index, "swapped": m.swapped
                })).collect::<Vec<_>>(),
            })
        }
    };
    let acoustic = match report.audio() {
        None => json!({"status": "not_requested"}),
        Some(_) => json!({
            "status": if pair.left.audio_scope == Scope::Incomplete || pair.right.audio_scope == Scope::Incomplete { "incomplete" } else { "scope_unknown" },
            "direct_records": pair.audio_evidence.iter().map(|m| json!({
                "index": m.index, "swapped": m.swapped
            })).collect::<Vec<_>>(),
        }),
    };
    let mut document = json!({
        "format": "uncopy.pair-analysis",
        "schema_version": 1,
        "uncopy_version": env!("CARGO_PKG_VERSION"),
        "paths_may_be_lossy": false,
        "left": {"path": path_text(report.left())?, "blake3": blake3::Hash::from_bytes(a).to_hex().to_string(), "size_bytes": left_bytes},
        "right": {"path": path_text(report.right())?, "blake3": blake3::Hash::from_bytes(b).to_hex().to_string(), "size_bytes": right_bytes},
        "exact": exact,
        "visual": visual,
        "acoustic": acoustic,
        "spatial": spatial::document(report)?,
        "track_inventory": {"left": inventory(report.left_tracks()), "right": inventory(report.right_tracks())},
        "track_findings": track_findings(report),
        "decoded_audio_tracks": audio_tracks(report),
        "coverage": {
            "left": {"visual": coverage(&pair.left.visual, pair.left.visual_scope), "acoustic": coverage(&pair.left.audio, pair.left.audio_scope)},
            "right": {"visual": coverage(&pair.right.visual, pair.right.visual_scope), "acoustic": coverage(&pair.right.audio, pair.right.audio_scope)},
        },
        "limitations": [
            "Unconfirmed material is not proven unique.",
            "Observed extent is not lossless content coverage.",
            "Acoustic intervals are not stream-indexed.",
            "Sample equality does not establish timing or metadata retention.",
            "No deletion recommendation."
        ],
    });
    // Move the potentially large legacy trees directly into the final envelope.
    // Passing them through nested json! invocations would clone every position.
    if let Some(visual) = report.visual() {
        document["visual"]["evidence"] = legacy_json(|out| reporting::write_report(out, visual))?;
    }
    if let Some(audio) = report.audio() {
        document["acoustic"]["evidence"] =
            legacy_json(|out| reporting::write_audio_report(out, audio))?;
    }
    Ok(document)
}

/// Serialize only after validating the snapshot, then revalidate before
/// no-clobber publication in the destination directory.
pub(super) fn export(
    path: &Path,
    report: &Analysis,
    native_edges: Option<&crate::pair_native_edge::Check>,
    pcm_edges: Option<&crate::pair_pcm_edge::Check>,
) -> io::Result<()> {
    reporting::preflight_outputs([Some(path)])?;
    let mut value = document(report)?;
    if let Some(native_edges) = native_edges {
        value["visual"]["native_edge_probes"] = native_edges.evidence.clone();
        if let Some([left, right]) = &native_edges.capped_coverage {
            let pair = report.pair()?;
            value["visual"]["probe_capped_coverage"] = json!({
                "profile": "shorten_only_on_observed_native_raster_difference_v1",
                "continuous_coverage_verified": false,
                "left": coverage(left, pair.left.visual_scope),
                "right": coverage(right, pair.right.visual_scope),
            });
        }
    }
    if let Some(pcm_edges) = pcm_edges {
        value["acoustic"]["pcm_edge_probes"] = pcm_edges.evidence.clone();
        if let Some([left, right]) = &pcm_edges.capped_coverage {
            let pair = report.pair()?;
            value["acoustic"]["probe_capped_coverage"] = json!({
                "profile": "shorten_only_on_observed_native_pcm_difference_v1",
                "continuous_coverage_verified": false,
                "left": coverage(left, pair.left.audio_scope),
                "right": coverage(right, pair.right.audio_scope),
            });
        }
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut out = BufWriter::with_capacity(64 * 1024, temp.as_file_mut());
        serde_json::to_writer(&mut out, &value).map_err(io::Error::other)?;
        writeln!(out)?;
        out.flush()?;
    }
    drop(value);
    temp.as_file_mut().sync_all()?;
    report.revalidate()?;
    temp.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use uncopy_core::analysis::{Options, analyze};

    #[test]
    fn stale_snapshot_does_not_create_report() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mp4");
        let b = dir.path().join("b.mp4");
        let destination = dir.path().join("report.json");
        fs::write(&a, b"old bytes").unwrap();
        fs::copy(&a, &b).unwrap();
        let analysis = analyze(&a, &b, Options::default()).unwrap();
        fs::write(&a, b"new bytes").unwrap();
        assert!(export(&destination, &analysis, None, None).is_err());
        assert!(!destination.exists());
    }
}
