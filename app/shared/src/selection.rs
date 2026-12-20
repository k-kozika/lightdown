use anyhow::{Result, ensure};
use iroh::EndpointId;
use lightdown::{Entry, MAX_ENTRIES, MAX_NAME_BYTES};
use serde::Serialize;
use std::collections::BTreeMap;

/// Apply the same portable rules to local files, SAF paths and ZIP entries.
/// No normalization of a peer-controlled name into a different destination.
pub fn validate_name(name: &str) -> Result<()> {
    ensure!(name.len() <= MAX_NAME_BYTES, "Name too long: {name:?}");
    for part in name.split('/') {
        let base = part.split('.').next().unwrap().trim_end().to_uppercase();
        let reserved = matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["LPT", "COM"].iter().any(|prefix| {
            base.strip_prefix(prefix)
                .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
        });
        ensure!(
            !part.is_empty()
                && !part.ends_with([' ', '.'])
                && !reserved
                && !part
                    .chars()
                    .any(|c| c.is_control() || r#"\:*?"<>|"#.contains(c)),
            "Unsafe file name: {name:?}"
        );
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub id: u32,
    pub label: String,
    pub depth: u32,
    pub folder: bool,
    pub checked: bool,
    pub partial: bool,
}

/// A row covers a contiguous range of leaves. Row 0 is the entire listing.
struct Node {
    label: String,
    depth: u32,
    folder: bool,
    leaves: std::ops::Range<usize>,
}

#[derive(Default)]
struct Branch {
    entry: Option<Entry>,
    children: BTreeMap<String, (String, Branch)>,
}

impl Branch {
    fn flatten(self, label: String, depth: u32, nodes: &mut Vec<Node>, files: &mut Vec<Entry>) {
        let index = nodes.len();
        nodes.push(Node {
            label,
            depth,
            folder: self.entry.is_none(),
            leaves: files.len()..files.len(),
        });
        if let Some(entry) = self.entry {
            files.push(entry);
        }
        for (part, branch) in self.children.into_values() {
            branch.flatten(part, depth + 1, nodes, files);
        }
        nodes[index].leaves.end = files.len();
    }
}

pub struct Selection {
    peer: EndpointId,
    nodes: Vec<Node>,
    files: Vec<Entry>,
    // Each leaf remembers whether it was selected through a folder.
    selected: BTreeMap<usize, bool>,
}

#[derive(Clone, Debug)]
pub struct Download {
    pub peer: EndpointId,
    pub files: Vec<Entry>,
    pub collection: bool,
}

impl Selection {
    pub fn new(peer: EndpointId, entries: Vec<Entry>) -> Result<Self> {
        ensure!(entries.len() <= MAX_ENTRIES, "Too many files");
        let mut root = Branch::default();
        for entry in entries {
            validate_name(&entry.name)?;
            let mut node = &mut root;
            for part in entry.name.split('/') {
                ensure!(node.entry.is_none(), "File/folder conflict: {}", entry.name);
                let (spelling, child) = node
                    .children
                    .entry(part.to_lowercase())
                    .or_insert_with(|| (part.to_owned(), Branch::default()));
                ensure!(spelling == part, "Case conflict: {spelling} and {part}");
                node = child;
            }
            ensure!(
                node.children.is_empty() && node.entry.as_ref().is_none_or(|e| e == &entry),
                "Conflicting paths: {}",
                entry.name
            );
            node.entry = Some(entry);
        }
        let mut nodes = vec![];
        let mut files = vec![];
        root.flatten("All files".into(), 0, &mut nodes, &mut files);
        Ok(Self {
            peer,
            nodes,
            files,
            selected: BTreeMap::new(),
        })
    }

    pub fn rows(&self) -> Vec<Row> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(id, node)| {
                let n = self.selected.range(node.leaves.clone()).count();
                Row {
                    id: id as u32,
                    label: node.label.clone(),
                    depth: node.depth,
                    folder: node.folder,
                    checked: n > 0 && n == node.leaves.len(),
                    partial: n > 0 && n < node.leaves.len(),
                }
            })
            .collect()
    }

    pub fn select(&mut self, id: u32, checked: bool) {
        let Some(node) = self.nodes.get(id as usize) else {
            return;
        };
        if checked {
            self.selected
                .extend(node.leaves.clone().map(|i| (i, node.folder)));
        } else {
            self.selected.retain(|i, _| !node.leaves.contains(i));
        }
    }

    pub fn count(&self) -> usize {
        self.selected.len()
    }

    pub fn prepare_download(&self) -> Result<Download> {
        ensure!(!self.selected.is_empty(), "Select files first");
        Ok(Download {
            peer: self.peer,
            files: self
                .selected
                .keys()
                .map(|&i| self.files[i].clone())
                .collect(),
            collection: self.selected.len() > 1 || self.selected.values().any(|&folder| folder),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_blobs::Hash;
    fn entry(name: &str) -> Entry {
        Entry {
            name: name.into(),
            hash: Hash::EMPTY,
        }
    }
    #[test]
    fn folder_subset_aliases_and_file_downloads() {
        let peer = iroh::SecretKey::generate().public();
        let mut sel = Selection::new(
            peer,
            ["旅/a", "旅/b", "旅/c", "旅/a", "doc.pdf"]
                .map(entry)
                .to_vec(),
        )
        .unwrap();
        let row = |name: &str| sel.rows().into_iter().find(|r| r.label == name).unwrap().id;
        let (dir, a, b, pdf) = (row("旅"), row("a"), row("b"), row("doc.pdf"));
        sel.select(dir, true);
        assert_eq!(sel.count(), 3);
        sel.select(a, false);
        sel.select(b, false);
        assert!(sel.rows()[dir as usize].partial);
        let plan = sel.prepare_download().unwrap();
        assert!(plan.collection);
        assert_eq!(plan.files, vec![entry("旅/c")]);
        sel.select(0, true);
        assert_eq!(sel.count(), 4);
        sel.select(0, false);
        sel.select(pdf, true);
        assert!(!sel.prepare_download().unwrap().collection);
        sel.select(dir, true);
        sel.select(dir, false);
        assert!(!sel.prepare_download().unwrap().collection);
        assert_eq!(plan.files.len(), 1);
    }
    #[test]
    fn rejects_unsafe_names_and_ambiguous_destinations() {
        for path in [
            "", "../x", "/a", "a//b", "a/./b", "C:/x", "a\\b", "x:y", "lpt1.txt", "a.",
        ] {
            assert!(validate_name(path).is_err(), "{path}");
        }
        let peer = iroh::SecretKey::generate().public();
        for pair in [["a", "a/b"], ["a/b", "a"], ["A", "a"], ["a/b", "A/b"]] {
            assert!(Selection::new(peer, pair.map(entry).to_vec()).is_err());
        }
        let mut other = entry("a");
        other.hash = Hash::new(b"different");
        assert!(Selection::new(peer, vec![entry("a"), other]).is_err());
    }
}
