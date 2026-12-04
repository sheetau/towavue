use super::*;
use std::collections::HashSet;
use towavue_runtime_windows::FileSearchResult;

/// Indices in the one published Everything reply. History can promote a hit,
/// but cannot supply another path or change the order within a group.
#[derive(Default)]
pub(super) struct IndexOrder {
    revision: Option<u64>,
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    query: String,
    pub exact: Vec<usize>,
    pub recent: Vec<usize>,
    pub other: Vec<usize>,
}

impl IndexOrder {
    pub fn update(&mut self, result: &FileSearchResult, sources: &OpenSources<'_>, query: &str) {
        let files = &sources.files[..sources.files.len().min(crate::menu::RECENT_MENU_LIMIT)];
        let folders = &sources.folders[..sources.folders.len().min(crate::menu::RECENT_MENU_LIMIT)];
        if sources.search_revision.is_some()
            && self.revision == sources.search_revision
            && self.files == files
            && self.folders == folders
            && self.query == query
        {
            return;
        }
        self.revision = sources.search_revision;
        self.files = files.to_vec();
        self.folders = folders.to_vec();
        self.query = query.to_owned();
        self.exact.clear();
        self.recent.clear();
        self.other.clear();
        let keys = |paths: &[PathBuf]| {
            paths
                .iter()
                .map(|p| normalized(&p.to_string_lossy()))
                .collect::<HashSet<_>>()
        };
        let file_keys = keys(files);
        let folder_keys = keys(folders);
        let literal = Path::new(query);
        let exact = literal
            .is_absolute()
            .then(|| normalized(&literal.to_string_lossy()));
        let promote_recent = !explicit_expression(query);
        for (index, path) in result.paths.iter().enumerate() {
            let key = normalized(&path.to_string_lossy());
            if exact.as_ref() == Some(&key) {
                self.exact.push(index);
            } else if promote_recent
                && (if result.folders.contains(path) {
                    &folder_keys
                } else {
                    &file_keys
                })
                .contains(&key)
            {
                self.recent.push(index);
            } else {
                self.other.push(index);
            }
        }
    }
}

/// A drive-letter colon belongs to a literal Windows path. Preserve the
/// index's complete ordering for user-supplied operators, grouping and wildcards.
pub(super) fn explicit_expression(query: &str) -> bool {
    let absolute = Path::new(query).is_absolute();
    let rest = if absolute && query.as_bytes().get(1) == Some(&b':') {
        &query[2..]
    } else {
        query
    };
    rest.contains([':', '"', '*', '?', '|', '<', '>'])
        || !absolute && rest.contains(['!', '(', ')'])
        || rest
            .split_whitespace()
            .any(|term| matches!(term, "AND" | "OR" | "NOT"))
}
