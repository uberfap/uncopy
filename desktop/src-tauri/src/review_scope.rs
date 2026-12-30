//! Native annotation schema scoped to immutable admitted evidence. A WebView
//! bug or stale record selection cannot persist an invalid review that blocks
//! reopening the application. This validates annotations, never source media.
use crate::sessions::{self, MAX_SAFE_REVISION, Stored};
use serde_json::{Map, Value};
use std::path::Path;
use uncopy_review::model::Evidence;

#[derive(Debug)]
pub enum ReviewScope {
    Library {
        record_pairs: Vec<u32>,
        pair_count: usize,
    },
    Pair {
        records: Vec<usize>,
    },
}
fn object(value: &Value) -> Result<&Map<String, Value>, String> {
    value.as_object().ok_or("Expected a review object.".into())
}
fn index(key: &str) -> Result<usize, String> {
    let id = key.parse::<usize>().map_err(|_| "Invalid review index.")?;
    if id.to_string() != key {
        return Err("Invalid review index.".into());
    }
    Ok(id)
}
fn number(value: &Value) -> Result<usize, String> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("Invalid review index.".into())
}
fn decision(value: &Value, pair: bool) -> Result<bool, String> {
    let d = object(value)?;
    if d.keys().any(|k| k != "verdict" && k != "note") {
        return Err("Unknown annotation field.".into());
    }
    let confirmed = match d.get("verdict") {
        None => false,
        Some(v) => match v.as_str() {
            Some("confirmed") => true,
            Some("false_positive" | "uncertain") => false,
            _ => return Err("Invalid review verdict.".into()),
        },
    };
    if let Some(value) = d.get("note") {
        let note = value.as_str().ok_or("Invalid review note.")?;
        // The pair UI has always limited notes to 8192 UTF-16 code units.
        if pair && note.encode_utf16().count() > 8192 {
            return Err("Pair review note exceeds limit.".into());
        }
    }
    Ok(confirmed)
}
pub struct SavedReviewRead {
    pub saved: Option<Stored>,
    pub issue: Option<String>,
}
impl ReviewScope {
    // Invalid durable data never prevents opening the immutable evidence.
    // Instead the caller admits a view-only handle and offers recovery copy.
    pub fn read_saved(&self, root: &Path, key: &str) -> SavedReviewRead {
        let result = sessions::read(root, key).and_then(|saved| {
            if let Some(record) = saved.as_ref() {
                if record.revision > MAX_SAFE_REVISION {
                    return Err("Saved revision exceeds the exact review revision limit.".into());
                }
                self.validate(key, &record.data)?;
            }
            Ok(saved)
        });
        match result {
            Ok(saved) => SavedReviewRead { saved, issue: None },
            Err(error) => SavedReviewRead {
                saved: None,
                issue: Some(format!("Saved review is unavailable: {error}")),
            },
        }
    }
    pub fn library(report: &Evidence) -> Result<Self, String> {
        let mut record_pairs = vec![u32::MAX; report.matches.len()];
        for (pair, p) in report.pairs.iter().enumerate() {
            let pair = u32::try_from(pair).map_err(|_| "Too many review pairs.")?;
            for group in &p.groups {
                for &id in &group.members {
                    let slot = record_pairs
                        .get_mut(id)
                        .ok_or("Review pair references an unknown alignment.")?;
                    if *slot != u32::MAX {
                        return Err("Alignment belongs to multiple review groups.".into());
                    }
                    *slot = pair;
                }
            }
        }
        if record_pairs.contains(&u32::MAX) {
            return Err("An alignment has no review pair.".into());
        }
        Ok(Self::Library {
            record_pairs,
            pair_count: report.pairs.len(),
        })
    }
    pub fn pair(report: &Value) -> Result<Self, String> {
        let left = report["left"]["path"]
            .as_str()
            .ok_or("Missing left source identity.")?;
        let right = report["right"]["path"]
            .as_str()
            .ok_or("Missing right source identity.")?;
        if left == right {
            return Err("Pair source identities must differ.".into());
        }
        let visual = object(&report["visual"])?;
        if visual.get("status").and_then(Value::as_str) == Some("not_requested") {
            if visual
                .get("direct_records")
                .is_some_and(|records| !records.as_array().is_some_and(Vec::is_empty))
            {
                return Err("Unrequested visual analysis contains records.".into());
            }
            return Ok(Self::Pair {
                records: Vec::new(),
            });
        }
        let evidence = report["visual"]["evidence"]["matches"]
            .as_array()
            .ok_or("Missing visual evidence.")?;
        let direct = report["visual"]["direct_records"]
            .as_array()
            .ok_or("Missing direct evidence records.")?;
        let mut records = Vec::with_capacity(direct.len());
        for entry in direct {
            let i = number(&entry["index"])?;
            let record = evidence.get(i).ok_or("Unknown direct evidence record.")?;
            let swapped = entry["swapped"]
                .as_bool()
                .ok_or("Invalid direct evidence direction.")?;
            let (a, b) = if swapped {
                (right, left)
            } else {
                (left, right)
            };
            if record["left"].as_str() != Some(a) || record["right"].as_str() != Some(b) {
                return Err("Direct record belongs to another pair.".into());
            }
            records.push(i);
        }
        records.sort_unstable();
        if records.windows(2).any(|p| p[0] == p[1]) {
            return Err("Duplicate direct record.".into());
        }
        // An omitted direct record would silently shrink the accepted scope.
        for (i, record) in evidence.iter().enumerate() {
            let l = record["left"].as_str();
            let r = record["right"].as_str();
            let belongs =
                l == Some(left) && r == Some(right) || l == Some(right) && r == Some(left);
            if belongs && records.binary_search(&i).is_err() {
                return Err("Missing direct record.".into());
            }
        }
        Ok(Self::Pair { records })
    }
    pub fn entries(&self) -> usize {
        match self {
            Self::Library { record_pairs, .. } => record_pairs.len(),
            Self::Pair { records } => records.len(),
        }
    }
    pub fn validate(&self, key: &str, data: &Value) -> Result<(), String> {
        let root = object(data)?;
        if data["schema"].as_u64() != Some(1) {
            return Err("Unsupported review session schema.".into());
        }
        let decisions = object(&data["decisions"])?;
        match self {
            Self::Library {
                record_pairs,
                pair_count,
            } => {
                if root.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "schema" | "selected" | "decisions" | "unrelated"
                    )
                }) {
                    return Err("Unknown library review field.".into());
                }
                let selected = number(&data["selected"])?;
                if selected >= record_pairs.len() && !(record_pairs.is_empty() && selected == 0) {
                    return Err("Invalid saved selection.".into());
                }
                let unrelated = object(&data["unrelated"])?;
                for (id, note) in unrelated {
                    if index(id)? >= *pair_count || note.as_str().is_none() {
                        return Err("Invalid unrelated pair annotation.".into());
                    }
                }
                for (id, annotation) in decisions {
                    let record = index(id)?;
                    let pair = record_pairs.get(record).ok_or("Unknown alignment index.")?;
                    if decision(annotation, false)? && unrelated.contains_key(&pair.to_string()) {
                        return Err("Confirmed alignment conflicts with unrelated pair.".into());
                    }
                }
            }
            Self::Pair { records } => {
                if root
                    .keys()
                    .any(|k| !matches!(k.as_str(), "schema" | "report_hash" | "decisions"))
                {
                    return Err("Unknown pair review field.".into());
                }
                if data["report_hash"].as_str() != Some(key) {
                    return Err("Pair review identity mismatch.".into());
                }
                for (id, annotation) in decisions {
                    if records.binary_search(&index(id)?).is_err() {
                        return Err("Unknown direct alignment index.".into());
                    }
                    decision(annotation, true)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn library_scope_rejects_unknown_indices_and_conflicting_verdicts() {
        let scope = ReviewScope::Library {
            record_pairs: vec![0, 0, 1],
            pair_count: 2,
        };
        let valid = json!({"schema":1,"selected":2,"decisions":{"0":{"verdict":"confirmed"},"2":{"note":"check"}},"unrelated":{"1":""}});
        assert!(scope.validate("", &valid).is_ok());
        let mut bad = valid.clone();
        bad["unrelated"]["0"] = json!("not related");
        assert!(scope.validate("", &bad).is_err());
        let mut bad = valid.clone();
        bad["selected"] = json!(3);
        assert!(scope.validate("", &bad).is_err());
        let mut bad = valid.clone();
        bad["decisions"]["3"] = json!({"verdict":"confirmed"});
        assert!(scope.validate("", &bad).is_err());
        let mut bad = valid.clone();
        bad["decisions"]["00"] = json!({"note":"bad index"});
        assert!(scope.validate("", &bad).is_err());
        let mut bad = valid.clone();
        bad["decisions"]["0"]["verdict"] = json!("accepted");
        assert!(scope.validate("", &bad).is_err());
        let mut bad = valid.clone();
        bad["unrelated"]["1"] = json!(false);
        assert!(scope.validate("", &bad).is_err());
        let empty = ReviewScope::Library {
            record_pairs: vec![],
            pair_count: 0,
        };
        assert!(
            empty
                .validate(
                    "",
                    &json!({"schema":1,"selected":0,"decisions":{},"unrelated":{}})
                )
                .is_ok()
        );
    }
    #[test]
    fn read_saved_conflicts_and_corruption_are_recoverable_without_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let key = "d".repeat(64);
        let scope = ReviewScope::Library {
            record_pairs: vec![0],
            pair_count: 1,
        };
        let no_saved = scope.read_saved(dir.path(), &key);
        assert!(no_saved.saved.is_none() && no_saved.issue.is_none());
        let valid = json!({"schema":1,"selected":0,"decisions":{},"unrelated":{}});
        sessions::save(dir.path(), &key, 0, valid).unwrap();
        let admitted = scope.read_saved(dir.path(), &key);
        assert_eq!(admitted.saved.unwrap().revision, 1);
        assert!(admitted.issue.is_none());
        let path = dir.path().join(format!("{key}.json"));
        for bad in [
            b"{broken".to_vec(),
            serde_json::to_vec(&json!({"revision":2,"data":{"schema":1,"selected":2,"decisions":{},"unrelated":{}}})).unwrap(),
            serde_json::to_vec(&json!({"revision":MAX_SAFE_REVISION+1,"data":{"schema":1,"selected":0,"decisions":{},"unrelated":{}}})).unwrap()
        ]{
            std::fs::write(&path,&bad).unwrap();
            let bad_read=scope.read_saved(dir.path(),&key);
            assert!(bad_read.saved.is_none()&&bad_read.issue.is_some());
            assert_eq!(std::fs::read(&path).unwrap(),bad);
        }
    }
    fn pair_fixture() -> Value {
        json!({"left":{"path":"a"},"right":{"path":"b"},"visual":{
            "status":"reported_profile","evidence":{"matches":[{"left":"a","right":"b"},{"left":"c","right":"d"},{"left":"b","right":"a"}]},
            "direct_records":[{"index":2,"swapped":true},{"index":0,"swapped":false}]
        }})
    }
    #[test]
    fn pair_scope_retains_sparse_original_members_and_exact_hash() {
        let scope = ReviewScope::pair(&pair_fixture()).unwrap();
        assert_eq!(scope.entries(), 2);
        let valid = json!({"schema":1,"report_hash":"identity","decisions":{"0":{"verdict":"confirmed"},"2":{"note":"review"}}});
        assert!(scope.validate("identity", &valid).is_ok());
        assert!(scope.validate("other", &valid).is_err());
        let mut bad = valid.clone();
        bad["decisions"]["1"] = json!({"verdict":"confirmed"});
        assert!(scope.validate("identity", &bad).is_err());
        let mut bad = valid.clone();
        bad["decisions"]["0"]["note"] = json!("🚀".repeat(4097));
        assert!(scope.validate("identity", &bad).is_err());
        let mut bad = pair_fixture();
        bad["visual"]["direct_records"][0]["swapped"] = json!(false);
        assert!(ReviewScope::pair(&bad).is_err());
        let mut bad = pair_fixture();
        bad["visual"]["direct_records"] = json!([{"index":0,"swapped":false}]);
        assert!(ReviewScope::pair(&bad).is_err());
    }
}
