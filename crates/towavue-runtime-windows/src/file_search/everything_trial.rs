//! Opt-in comparison against the real local Everything index, with the normal
//! recursive scan as the oracle. No index configuration or product dependency.
use super::*;
use std::{collections::HashMap, path::Path, process::Command, time::Instant};

fn eligible_parent(root: &Path, parent: &Path, known: &mut HashMap<PathBuf, bool>) -> bool {
    if parent == root {
        return true;
    }
    if let Some(&allowed) = known.get(parent) {
        return allowed;
    }
    let allowed = parent
        .strip_prefix(root)
        .is_ok_and(|relative| relative.components().count() < DEPTH_LIMIT)
        && parent
            .parent()
            .is_some_and(|p| eligible_parent(root, p, known))
        && fs::symlink_metadata(parent)
            .is_ok_and(|meta| meta.is_dir() && meta.file_attributes() & REPARSE_POINT == 0)
        && fs::read_dir(parent).is_ok();
    known.insert(parent.to_owned(), allowed);
    allowed
}

#[test]
#[ignore = "requires a running Everything index, TOWAVUE_TRIAL_ES and an indexed TOWAVUE_TRIAL_ROOT"]
fn compare_recursive_palette_results() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::var_os("TOWAVUE_TRIAL_ROOT").ok_or("missing trial root")?);
    let es = PathBuf::from(std::env::var_os("TOWAVUE_TRIAL_ES").ok_or("missing ES executable")?);
    assert!(root.is_absolute() && es.is_absolute());
    let output = std::env::temp_dir().join(format!("towavue-es-{}.txt", std::process::id()));
    let mut equal = true;
    // These four fixed expressions have a known candidate superset. General
    // user expressions must be parsed before attempting server-side filtering.
    for (query, filter) in [
        ("image", "regex:i.*m.*a.*g.*e"),
        ("日本", "regex:日.*本"),
        ("ext:png", "ext:png"),
        (
            "unmatched-sample",
            "regex:u.*n.*m.*a.*t.*c.*h.*e.*d.*-.*s.*a.*m.*p.*l.*e",
        ),
    ] {
        let request = FileSearchRequest {
            root: root.clone(),
            query: query.into(),
            scope: FileSearchScope::RecursiveFiles,
        };
        let expression = FileQuery::new(query, None);
        assert!(expression.error().is_none());
        let mut scans = Vec::new();
        let mut indexed = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let baseline = scan(request.clone(), &Cancellation::default()).ok_or("cancelled")?;
            assert!(baseline.error.is_none());
            scans.push(start.elapsed());
            let start = Instant::now();
            // Fetch all candidates before applying the normal ranking and cap.
            let status = Command::new(&es)
                .args(["-timeout", "3000", "-path"])
                .arg(&root)
                .args(["/a-d", filter, "-export-txt"])
                .arg(&output)
                .status()?;
            if !status.success() {
                return Err("Everything query failed".into());
            }
            let paths = fs::read_to_string(&output)?;
            let mut parents = HashMap::new();
            let mut best = BinaryHeap::new();
            let mut count = 0;
            for line in paths.trim_start_matches('\u{feff}').lines() {
                let path = Path::new(line);
                if !path.starts_with(&root) || MediaKind::from_path(path).is_none() {
                    continue;
                }
                let Some(score) = expression.score(path) else {
                    continue;
                };
                if !path
                    .parent()
                    .is_some_and(|parent| eligible_parent(&root, parent, &mut parents))
                    || !fs::symlink_metadata(path)
                        .is_ok_and(|m| m.is_file() && m.file_attributes() & REPARSE_POINT == 0)
                {
                    continue;
                }
                count += 1;
                best.push((score, search_text(&path.to_string_lossy()), path));
                if best.len() > FILE_SEARCH_LIMIT {
                    best.pop();
                }
            }
            let ranked: Vec<_> = best
                .into_sorted_vec()
                .into_iter()
                .map(|(_, _, path)| path)
                .collect();
            indexed.push(start.elapsed());
            equal &= baseline.matches == count && baseline.paths == ranked && baseline.skipped == 0;
            println!(
                "query={query:?} scan_matches={} indexed_matches={count} same_order={} scan_skipped={}",
                baseline.matches,
                baseline.paths == ranked,
                baseline.skipped
            );
        }
        scans.sort();
        indexed.sort();
        println!(
            "median query={query:?} scan={:?} everything={:?}",
            scans[2], indexed[2]
        );
    }
    fs::remove_file(output)?;
    assert!(
        equal,
        "candidate set, total, ranking, cap or skip count differs"
    );
    Ok(())
}
