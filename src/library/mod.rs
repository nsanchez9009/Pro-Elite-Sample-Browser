//! The in-memory sample index: every file, its folder tree and its tags.
//!
//! Built for size and speed at ~150k files: all paths live in one string
//! arena, samples are sorted so that every folder's contents form one
//! contiguous range, and name order is precomputed so sorting search results
//! is a cheap integer sort.

pub mod naming;
pub mod scan;

use std::cmp::Ordering;
use std::ops::Range;
use std::path::{Path, PathBuf};

use naming::{Category, CategorySet, Group, Key, Kind, Tags};

pub type SampleId = u32;
pub type FolderId = u32;

/// One audio file found by a scan, before it goes into a [`Library`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    /// Index into the library's roots.
    pub root: u16,
    /// Path relative to the root, `/`-separated.
    pub rel_path: String,
    pub size: u64,
    /// Modification time, seconds since the Unix epoch.
    pub mtime: u64,
}

#[derive(Clone, Debug)]
struct Sample {
    root: u16,
    /// Byte range of the relative path in `Library::paths`.
    path: Range<u32>,
    /// Where the file name starts, as an offset into `Library::paths`.
    name_start: u32,
    /// Start of the lowercased file name in `Library::names_lower`.
    lower_start: u32,
    size: u64,
    mtime: u64,
    tags: Tags,
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub name: String,
    pub parent: Option<FolderId>,
    pub children: Vec<FolderId>,
    /// Every sample in this folder and below it.
    pub samples: Range<SampleId>,
}

/// What the sidebar asked to see.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Group(Group),
    Kind(Kind),
    Folder(FolderId),
}

/// Narrows a listing by tag, on top of the sidebar scope and the search.
/// Chosen categories combine with "or"; the kind and key must match as well.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TagFilter {
    /// The chosen categories; none chosen = any.
    categories: CategorySet,
    pub kind: Option<Kind>,
    /// Hearted samples only.
    pub favorites: bool,
    /// Samples that fit this key (`Key::fits`).
    pub key: Option<Key>,
}

impl TagFilter {
    pub const fn is_empty(self) -> bool {
        self.categories.is_empty() && self.kind.is_none() && !self.favorites && self.key.is_none()
    }

    pub const fn has(self, c: Category) -> bool {
        self.categories.contains(c)
    }

    /// Adds or removes one category, keeping the others.
    pub const fn toggle(&mut self, c: Category) {
        self.categories.toggle(c);
    }

    /// Chooses only `c`, or nothing if `c` was already the only choice.
    pub fn only(&mut self, c: Category) {
        let one = CategorySet::only(c);
        self.categories = if self.categories == one {
            CategorySet::empty()
        } else {
            one
        };
    }

    fn category_ok(self, tags: Tags) -> bool {
        self.categories.is_empty() || self.categories.intersects(tags.categories)
    }

    fn kind_ok(self, tags: Tags) -> bool {
        self.kind.is_none_or(|k| tags.kind == k)
    }

    /// With no key picked, whether the sample has one at all.
    fn key_ok(self, tags: Tags) -> bool {
        tags.key
            .is_some_and(|k| self.key.is_none_or(|picked| k.fits(picked)))
    }
}

/// How many samples of a listing each tag chip would show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagCounts {
    categories: [u32; Category::ALL.len()],
    kinds: [u32; 3],
    favorites: u32,
    key: u32,
}

impl TagCounts {
    pub const fn category(&self, c: Category) -> u32 {
        self.categories[c as usize]
    }

    pub const fn kind(&self, k: Kind) -> u32 {
        self.kinds[kind_index(k)]
    }

    pub const fn favorites(&self) -> u32 {
        self.favorites
    }

    /// Samples that fit the picked key, or have any key when none is picked.
    pub const fn key(&self) -> u32 {
        self.key
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    /// A random order that stays the same for the same seed.
    Shuffle(u64),
    /// Surest key first (from the name, then by confidence), then by name.
    Sure,
}

#[derive(Debug, Default)]
pub struct Library {
    roots: Vec<PathBuf>,
    /// Whether each root was reachable when it was last scanned.
    online: Vec<bool>,
    paths: String,
    names_lower: String,
    samples: Vec<Sample>,
    folders: Vec<Folder>,
    root_folders: Vec<FolderId>,
    /// `name_rank[id]` = position of sample `id` in file-name order.
    name_rank: Vec<u32>,
    favorites: Vec<bool>,
    group_counts: [u32; Group::ALL.len()],
    kind_counts: [u32; 3],
}

impl Library {
    /// Builds the index. `entries` may be in any order; `online[i]` says
    /// whether `roots[i]` could be read.
    pub fn build(roots: Vec<PathBuf>, online: Vec<bool>, mut entries: Vec<Entry>) -> Self {
        debug_assert_eq!(roots.len(), online.len());
        entries.retain(|e| usize::from(e.root) < roots.len());
        entries.sort_unstable_by(|a, b| {
            a.root
                .cmp(&b.root)
                .then_with(|| cmp_paths(&a.rel_path, &b.rel_path))
        });
        entries.dedup_by(|a, b| a.root == b.root && a.rel_path == b.rel_path);

        let total_bytes: usize = entries.iter().map(|e| e.rel_path.len()).sum();
        let mut lib = Self {
            paths: String::with_capacity(total_bytes),
            names_lower: String::with_capacity(total_bytes / 2),
            samples: Vec::with_capacity(entries.len()),
            ..Self::default()
        };

        for e in &entries {
            let start = arena_offset(&lib.paths);
            lib.paths.push_str(&e.rel_path);
            let name_off = e.rel_path.rfind('/').map_or(0, |i| i + 1);
            let name = &e.rel_path[name_off..];
            let lower_start = arena_offset(&lib.names_lower);
            lib.names_lower
                .extend(name.chars().map(|c| c.to_ascii_lowercase()));

            let tags = naming::tags_for(&e.rel_path);
            lib.count(tags, 1);

            lib.samples.push(Sample {
                root: e.root,
                path: start..arena_offset(&lib.paths),
                name_start: start + to_u32(name_off),
                lower_start,
                size: e.size,
                mtime: e.mtime,
                tags,
            });
        }

        lib.build_folders(&roots);
        lib.build_name_rank();
        lib.favorites = vec![false; lib.samples.len()];
        lib.roots = roots;
        lib.online = online;
        lib
    }

    /// Adds `sign` (1 or -1) for `tags` to the sidebar counts. A sample counts
    /// once per group it touches, however many categories it has there.
    fn count(&mut self, tags: Tags, sign: i32) {
        let mut groups = [false; Group::ALL.len()];
        for c in tags.categories.iter() {
            groups[group_index(c.group())] = true;
        }
        for (count, hit) in self.group_counts.iter_mut().zip(groups) {
            if hit {
                *count = count.saturating_add_signed(sign);
            }
        }
        let k = &mut self.kind_counts[kind_index(tags.kind)];
        *k = k.saturating_add_signed(sign);
    }

    fn build_folders(&mut self, roots: &[PathBuf]) {
        self.root_folders = roots
            .iter()
            .map(|root| {
                let id = to_u32(self.folders.len());
                self.folders.push(Folder {
                    name: display_name(root),
                    parent: None,
                    children: Vec::new(),
                    samples: 0..0,
                });
                id
            })
            .collect();

        // `stack[0]` is the current root folder, `stack[k]` the folder at depth k.
        let mut stack: Vec<FolderId> = Vec::new();
        let mut current_root = None;
        for i in 0..self.samples.len() {
            let id = to_u32(i);
            let root = self.samples[i].root;
            if current_root != Some(root) {
                current_root = Some(root);
                let root_folder = self.root_folders[usize::from(root)];
                self.folders[root_folder as usize].samples = id..id;
                stack.clear();
                stack.push(root_folder);
            }

            let rel = self.rel_path(id);
            let dirs: Vec<&str> = match rel.rfind('/') {
                Some(end) => rel[..end].split('/').collect(),
                None => Vec::new(),
            };
            let common = stack[1..]
                .iter()
                .zip(&dirs)
                .take_while(|(f, d)| self.folders[**f as usize].name == **d)
                .count();
            stack.truncate(1 + common);
            let new_dirs: Vec<String> = dirs[common..].iter().map(|d| (*d).to_owned()).collect();
            for name in new_dirs {
                let parent = *stack.last().expect("stack always holds the root folder");
                let fid = to_u32(self.folders.len());
                self.folders.push(Folder {
                    name,
                    parent: Some(parent),
                    children: Vec::new(),
                    samples: id..id,
                });
                self.folders[parent as usize].children.push(fid);
                stack.push(fid);
            }
            for &f in &stack {
                self.folders[f as usize].samples.end = id + 1;
            }
        }
    }

    fn build_name_rank(&mut self) {
        let mut order: Vec<SampleId> = (0..to_u32(self.samples.len())).collect();
        order.sort_unstable_by(|&a, &b| {
            self.name_lower(a)
                .cmp(self.name_lower(b))
                .then_with(|| self.file_name(a).cmp(self.file_name(b)))
                .then_with(|| a.cmp(&b))
        });
        self.name_rank = vec![0; order.len()];
        for (rank, &id) in order.iter().enumerate() {
            self.name_rank[id as usize] = to_u32(rank);
        }
    }

    // ---- queries -------------------------------------------------------------

    /// Fills `out` with the samples in `scope` whose file name contains every
    /// word of `search` (ASCII case-insensitive), in name order.
    pub fn query(&self, scope: Scope, search: &str, out: &mut Vec<SampleId>) {
        out.clear();
        let words: Vec<String> = search.split_whitespace().map(str::to_ascii_lowercase).collect();
        let range = match scope {
            Scope::Folder(f) => self.folders.get(f as usize).map_or(0..0, |f| f.samples.clone()),
            _ => 0..to_u32(self.samples.len()),
        };
        out.extend(range.filter(|&id| {
            let s = &self.samples[id as usize];
            let in_scope = match scope {
                Scope::All | Scope::Folder(_) => true,
                Scope::Group(g) => s.tags.categories.iter().any(|c| c.group() == g),
                Scope::Kind(k) => s.tags.kind == k,
            };
            in_scope && {
                let name = self.name_lower(id);
                words.iter().all(|w| name.contains(w.as_str()))
            }
        }));
        self.sort(out, SortKey::Name, true);
    }

    /// Keeps the samples in `ids` that pass `filter`, in order, and counts
    /// what each chip would show: category counts apply the kind filter but
    /// not the category one, and kind counts the other way round, so a count
    /// is what clicking that chip adds or leaves.
    pub fn filter_tags(&self, ids: &mut Vec<SampleId>, filter: TagFilter) -> TagCounts {
        let mut counts = TagCounts::default();
        ids.retain(|&id| {
            let tags = self.samples[id as usize].tags;
            let hearted = self.favorites[id as usize];
            let (category_ok, kind_ok) = (filter.category_ok(tags), filter.kind_ok(tags));
            let favorite_ok = !filter.favorites || hearted;
            let has_key = filter.key_ok(tags);
            let key_ok = filter.key.is_none() || has_key;
            // Each chip counts what it would show: every other filter applies.
            if kind_ok && favorite_ok && key_ok {
                for c in tags.categories.iter() {
                    counts.categories[c as usize] += 1;
                }
            }
            if category_ok && favorite_ok && key_ok {
                counts.kinds[kind_index(tags.kind)] += 1;
            }
            if category_ok && kind_ok && hearted && key_ok {
                counts.favorites += 1;
            }
            if category_ok && kind_ok && favorite_ok && has_key {
                counts.key += 1;
            }
            category_ok && kind_ok && favorite_ok && key_ok
        });
        counts
    }

    pub fn sort(&self, ids: &mut [SampleId], key: SortKey, ascending: bool) {
        match key {
            SortKey::Name => ids.sort_unstable_by_key(|&id| self.name_rank[id as usize]),
            SortKey::Size => {
                ids.sort_unstable_by_key(|&id| (self.samples[id as usize].size, self.name_rank[id as usize]))
            }
            SortKey::Shuffle(seed) => {
                ids.sort_unstable_by_key(|&id| (mix(u64::from(id) ^ seed), self.name_rank[id as usize]));
                return;
            }
            SortKey::Sure => {
                ids.sort_unstable_by_key(|&id| {
                    let tags = self.samples[id as usize].tags;
                    let conf = if tags.key.is_some() { tags.key_conf } else { 0 };
                    (std::cmp::Reverse(conf), self.name_rank[id as usize])
                });
                return;
            }
        }
        if !ascending {
            ids.reverse();
        }
    }

    // ---- accessors -----------------------------------------------------------

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub fn is_online(&self, root: usize) -> bool {
        self.online.get(root).copied().unwrap_or(false)
    }

    pub fn root_folder(&self, root: usize) -> FolderId {
        self.root_folders[root]
    }

    pub fn folder(&self, id: FolderId) -> &Folder {
        &self.folders[id as usize]
    }

    pub fn rel_path(&self, id: SampleId) -> &str {
        let p = &self.samples[id as usize].path;
        &self.paths[p.start as usize..p.end as usize]
    }

    pub fn file_name(&self, id: SampleId) -> &str {
        let s = &self.samples[id as usize];
        &self.paths[s.name_start as usize..s.path.end as usize]
    }

    fn name_lower(&self, id: SampleId) -> &str {
        let s = &self.samples[id as usize];
        let len = s.path.end - s.name_start;
        &self.names_lower[s.lower_start as usize..(s.lower_start + len) as usize]
    }

    pub fn abs_path(&self, id: SampleId) -> PathBuf {
        let s = &self.samples[id as usize];
        let mut p = self.roots[usize::from(s.root)].clone();
        p.extend(self.rel_path(id).split('/'));
        p
    }

    pub fn size(&self, id: SampleId) -> u64 {
        self.samples[id as usize].size
    }

    pub fn tags(&self, id: SampleId) -> Tags {
        self.samples[id as usize].tags
    }

    /// Replaces tags (e.g. with what analysis heard) and keeps the sidebar
    /// counts in step.
    pub fn set_tags(&mut self, updates: &[(SampleId, Tags)]) {
        for &(id, tags) in updates {
            let Some(s) = self.samples.get(id as usize) else {
                continue;
            };
            let old = s.tags;
            if old == tags {
                continue;
            }
            self.count(old, -1);
            self.count(tags, 1);
            self.samples[id as usize].tags = tags;
        }
    }

    /// What identifies a file's content for the analysis cache:
    /// (root, relative path, size, mtime).
    pub fn analysis_key(&self, id: SampleId) -> (u16, &str, u64, u64) {
        let s = &self.samples[id as usize];
        (s.root, self.rel_path(id), s.size, s.mtime)
    }

    pub fn is_favorite(&self, id: SampleId) -> bool {
        self.favorites[id as usize]
    }

    pub fn set_favorite(&mut self, id: SampleId, on: bool) {
        self.favorites[id as usize] = on;
    }

    pub fn group_count(&self, group: Group) -> u32 {
        self.group_counts[group_index(group)]
    }

    pub fn kind_count(&self, kind: Kind) -> u32 {
        self.kind_counts[kind_index(kind)]
    }

    /// The root a folder belongs to and the folder names leading to it, so a
    /// folder can be found again in a rebuilt library.
    pub fn folder_trail(&self, id: FolderId) -> (usize, Vec<String>) {
        let mut names = Vec::new();
        let mut cur = id;
        while let Some(parent) = self.folders[cur as usize].parent {
            names.push(self.folders[cur as usize].name.clone());
            cur = parent;
        }
        names.reverse();
        let root = self
            .root_folders
            .iter()
            .position(|&r| r == cur)
            .expect("every folder chain ends at a root");
        (root, names)
    }

    pub fn folder_at(&self, root: usize, trail: &[String]) -> Option<FolderId> {
        let mut cur = *self.root_folders.get(root)?;
        for name in trail {
            cur = *self.folders[cur as usize]
                .children
                .iter()
                .find(|&&c| self.folders[c as usize].name == *name)?;
        }
        Some(cur)
    }

    /// Finds the sample at `abs`, if it is in the library.
    pub fn find(&self, abs: &Path) -> Option<SampleId> {
        let (root, rel) = self
            .roots
            .iter()
            .enumerate()
            .find_map(|(i, r)| Some((i, abs.strip_prefix(r).ok()?)))?;
        let rel: Vec<&str> = rel.iter().map(|c| c.to_str()).collect::<Option<_>>()?;
        let rel = rel.join("/");
        let root = u16::try_from(root).ok()?;
        self.samples
            .binary_search_by(|s| {
                s.root
                    .cmp(&root)
                    .then_with(|| cmp_paths(&self.paths[s.path.start as usize..s.path.end as usize], &rel))
            })
            .ok()
            .map(to_u32)
    }
}

/// Orders paths folder by folder, case-insensitively, falling back to exact
/// order for names that differ only in case. Comparing whole components (not
/// raw strings) keeps every folder's contents contiguous.
pub fn cmp_paths(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('/');
    let mut ib = b.split('/');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = ascii_lower(x).cmp(ascii_lower(y)).then_with(|| x.cmp(y));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn ascii_lower(s: &str) -> impl Iterator<Item = u8> + '_ {
    s.bytes().map(|b| b.to_ascii_lowercase())
}

/// The name a root gets in the sidebar: its last path component.
pub fn display_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

const fn group_index(g: Group) -> usize {
    g as usize
}

const fn kind_index(k: Kind) -> usize {
    k as usize
}

/// The splitmix64 finalizer: turns nearby numbers into unrelated ones.
pub const fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn arena_offset(s: &str) -> u32 {
    to_u32(s.len())
}

/// Indexes are u32 to keep the index small; 4 GiB of paths is far beyond any
/// real sample library.
fn to_u32(n: usize) -> u32 {
    u32::try_from(n).expect("library exceeds 4 GiB of paths")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(root: u16, rel: &str, size: u64) -> Entry {
        Entry {
            root,
            rel_path: rel.to_owned(),
            size,
            mtime: 0,
        }
    }

    fn sample_lib() -> Library {
        let entries = vec![
            entry(0, "Pack B/Snares/Snare 2.wav", 300),
            entry(0, "Pack A/Kicks/kick 1.wav", 100),
            entry(0, "Pack A/Kicks/Kick 2.wav", 200),
            entry(0, "Pack A/Loops/Synth Loop 124bpm.wav", 900),
            entry(0, "Pack A Extra/Clap.wav", 50),
            entry(0, "top.wav", 10),
            entry(1, "Vocals/Vox Am.wav", 400),
        ];
        Library::build(
            vec!["/lib/one".into(), "/lib/two".into()],
            vec![true, true],
            entries,
        )
    }

    fn names(lib: &Library, ids: &[SampleId]) -> Vec<String> {
        ids.iter().map(|&id| lib.file_name(id).to_owned()).collect()
    }

    #[test]
    fn folders_are_contiguous_ranges() {
        let lib = sample_lib();
        let root = lib.folder(lib.root_folder(0));
        assert_eq!(root.name, "one");
        assert_eq!(root.samples, 0..6);
        let child_names: Vec<&str> = root
            .children
            .iter()
            .map(|&c| lib.folder(c).name.as_str())
            .collect();
        assert_eq!(child_names, ["Pack A", "Pack A Extra", "Pack B"]);

        let pack_a = lib.folder(root.children[0]);
        let mut ids: Vec<SampleId> = pack_a.samples.clone().collect();
        lib.sort(&mut ids, SortKey::Name, true);
        assert_eq!(
            names(&lib, &ids),
            ["kick 1.wav", "Kick 2.wav", "Synth Loop 124bpm.wav"]
        );

        let two = lib.folder(lib.root_folder(1));
        assert_eq!(two.samples, 6..7);
        assert_eq!(lib.folder(two.children[0]).name, "Vocals");
    }

    #[test]
    fn query_by_scope_and_words() {
        let lib = sample_lib();
        let mut out = Vec::new();

        lib.query(Scope::All, "KICK", &mut out);
        assert_eq!(names(&lib, &out), ["kick 1.wav", "Kick 2.wav"]);

        lib.query(Scope::All, "loop 124", &mut out);
        assert_eq!(names(&lib, &out), ["Synth Loop 124bpm.wav"]);

        lib.query(Scope::Group(Group::Drums), "", &mut out);
        assert_eq!(
            names(&lib, &out),
            ["Clap.wav", "kick 1.wav", "Kick 2.wav", "Snare 2.wav"]
        );

        lib.query(Scope::Kind(Kind::Loop), "", &mut out);
        assert_eq!(names(&lib, &out), ["Synth Loop 124bpm.wav"]);

        let pack_b = lib.folder(lib.root_folder(0)).children[2];
        lib.query(Scope::Folder(pack_b), "", &mut out);
        assert_eq!(names(&lib, &out), ["Snare 2.wav"]);

        lib.query(Scope::All, "nothing matches", &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn tag_filter_and_counts() {
        let lib = sample_lib();
        let all = |out: &mut Vec<SampleId>| lib.query(Scope::All, "", out);
        let mut out = Vec::new();

        all(&mut out);
        let counts = lib.filter_tags(&mut out, TagFilter::default());
        assert_eq!(out.len(), lib.len());
        assert_eq!(counts.category(Category::Kick), 2);
        assert_eq!(counts.category(Category::Snare), 1);
        assert_eq!(counts.category(Category::Brass), 0);
        assert_eq!(counts.kind(Kind::Loop), 1);

        // One category, then a second one with "or".
        let mut filter = TagFilter::default();
        filter.only(Category::Kick);
        all(&mut out);
        lib.filter_tags(&mut out, filter);
        assert_eq!(names(&lib, &out), ["kick 1.wav", "Kick 2.wav"]);
        filter.toggle(Category::Snare);
        all(&mut out);
        let counts = lib.filter_tags(&mut out, filter);
        assert_eq!(names(&lib, &out), ["kick 1.wav", "Kick 2.wav", "Snare 2.wav"]);
        // Category counts ignore the category filter itself.
        assert_eq!(counts.category(Category::Clap), 1);
        assert_eq!(counts.kind(Kind::Loop), 0);

        // The kind narrows the categories, and their counts.
        filter = TagFilter {
            kind: Some(Kind::Loop),
            ..TagFilter::default()
        };
        all(&mut out);
        let counts = lib.filter_tags(&mut out, filter);
        assert_eq!(names(&lib, &out), ["Synth Loop 124bpm.wav"]);
        assert_eq!(counts.category(Category::Kick), 0);

        // Clicking the only chosen category again clears it.
        filter = TagFilter::default();
        filter.only(Category::Kick);
        filter.only(Category::Kick);
        assert!(filter.is_empty());
    }

    #[test]
    fn a_sample_counts_under_each_of_its_categories() {
        let lib = Library::build(
            vec!["/r".into()],
            vec![true],
            vec![entry(0, "Pack/Snare Clap.wav", 1), entry(0, "Pack/Kick.wav", 1)],
        );
        let mut out = Vec::new();
        for c in [Category::Snare, Category::Clap] {
            let mut f = TagFilter::default();
            f.only(c);
            lib.query(Scope::All, "", &mut out);
            lib.filter_tags(&mut out, f);
            assert_eq!(names(&lib, &out), ["Snare Clap.wav"], "{c:?}");
        }
        lib.query(Scope::All, "", &mut out);
        let counts = lib.filter_tags(&mut out, TagFilter::default());
        assert_eq!(counts.category(Category::Snare), 1);
        assert_eq!(counts.category(Category::Clap), 1);
        assert_eq!(lib.group_count(Group::Drums), 2);
    }

    #[test]
    fn shuffle_is_stable_and_seeded() {
        let lib = sample_lib();
        let all: Vec<SampleId> = (0..to_u32(lib.len())).collect();
        let shuffled = |seed| {
            let mut ids = all.clone();
            lib.sort(&mut ids, SortKey::Shuffle(seed), true);
            ids
        };
        assert_eq!(shuffled(1), shuffled(1));
        assert_ne!(shuffled(1), shuffled(2));
        let mut sorted = shuffled(1);
        sorted.sort_unstable();
        assert_eq!(sorted, all);
    }

    #[test]
    fn favorites_filter_and_count() {
        let mut lib = sample_lib();
        let vox = lib.find(Path::new("/lib/two/Vocals/Vox Am.wav")).unwrap();
        let kick = lib.find(Path::new("/lib/one/Pack A/Kicks/Kick 2.wav")).unwrap();
        lib.set_favorite(vox, true);
        lib.set_favorite(kick, true);
        assert!(lib.is_favorite(vox));
        let mut ids = Vec::new();
        lib.query(Scope::All, "", &mut ids);
        let mut filter = TagFilter {
            favorites: true,
            ..TagFilter::default()
        };
        assert!(!filter.is_empty());
        let counts = lib.filter_tags(&mut ids, filter);
        ids.sort_unstable();
        let mut want = vec![vox, kick];
        want.sort_unstable();
        assert_eq!(ids, want);
        assert_eq!(counts.favorites(), 2);
        assert_eq!(
            counts.category(Category::Kick),
            1,
            "category counts respect the heart"
        );

        // The heart's own count ignores the heart, like other chips.
        filter = TagFilter::default();
        filter.only(Category::Kick);
        lib.query(Scope::All, "", &mut ids);
        let counts = lib.filter_tags(&mut ids, filter);
        assert_eq!(counts.favorites(), 1);
        lib.set_favorite(kick, false);
        assert!(!lib.is_favorite(kick));
    }

    #[test]
    fn key_filter_counts_and_surest_first() {
        use naming::{Key, Mode, NAME_SURE};
        let mut lib = Library::build(
            vec!["/r".into()],
            vec![true],
            ["a", "b", "c", "d", "e", "f"]
                .iter()
                .map(|n| entry(0, &format!("{n}.wav"), 1))
                .collect(),
        );
        let tag = |kind, pitch, mode, key_conf| Tags {
            kind,
            key: Some(Key { pitch, mode }),
            key_conf,
            ..Tags::default()
        };
        let id = |n: &str| lib.find(Path::new(&format!("/r/{n}.wav"))).unwrap();
        let updates = [
            (id("a"), tag(Kind::Loop, 9, Mode::Minor, 100)),
            (id("b"), tag(Kind::Loop, 0, Mode::Major, 200)),
            (id("c"), tag(Kind::OneShot, 9, Mode::Unspecified, 150)),
            (id("d"), tag(Kind::Loop, 4, Mode::Minor, 250)),
            (id("e"), tag(Kind::Loop, 9, Mode::Minor, NAME_SURE)),
            (id("f"), Tags::default()),
        ];
        lib.set_tags(&updates);
        let mut ids = Vec::new();

        // No key picked: the key chip counts every keyed sample.
        lib.query(Scope::All, "", &mut ids);
        assert_eq!(lib.filter_tags(&mut ids, TagFilter::default()).key(), 5);

        // A minor: the key itself, its relative and mode-less A or C.
        let mut filter = TagFilter {
            key: Some(Key {
                pitch: 9,
                mode: Mode::Minor,
            }),
            ..TagFilter::default()
        };
        assert!(!filter.is_empty());
        lib.query(Scope::All, "", &mut ids);
        let counts = lib.filter_tags(&mut ids, filter);
        assert_eq!(names(&lib, &ids), ["a.wav", "b.wav", "c.wav", "e.wav"]);
        assert_eq!(counts.key(), 4);
        assert_eq!(
            counts.kind(Kind::Loop),
            3,
            "other chips count with the key applied"
        );

        // Surest first: the named key, then by confidence.
        lib.sort(&mut ids, SortKey::Sure, false);
        assert_eq!(names(&lib, &ids), ["e.wav", "b.wav", "c.wav", "a.wav"]);

        // With the kind too; the key count keeps the kind.
        filter.kind = Some(Kind::Loop);
        lib.query(Scope::All, "", &mut ids);
        let counts = lib.filter_tags(&mut ids, filter);
        assert_eq!(names(&lib, &ids), ["a.wav", "b.wav", "e.wav"]);
        assert_eq!(counts.key(), 3);

        // A key nothing fits: empty, and the count says so.
        filter = TagFilter {
            key: Some(Key {
                pitch: 8,
                mode: Mode::Major,
            }),
            ..TagFilter::default()
        };
        lib.query(Scope::All, "", &mut ids);
        let counts = lib.filter_tags(&mut ids, filter);
        assert!(ids.is_empty());
        assert_eq!(counts.key(), 0);
    }

    #[test]
    fn sort_by_size() {
        let lib = sample_lib();
        let mut ids: Vec<SampleId> = (0..to_u32(lib.len())).collect();
        lib.sort(&mut ids, SortKey::Size, false);
        let sizes: Vec<u64> = ids.iter().map(|&id| lib.size(id)).collect();
        assert_eq!(sizes, [900, 400, 300, 200, 100, 50, 10]);
    }

    #[test]
    fn paths_round_trip() {
        let lib = sample_lib();
        for id in 0..to_u32(lib.len()) {
            assert_eq!(lib.find(&lib.abs_path(id)), Some(id));
        }
        assert_eq!(lib.find(Path::new("/elsewhere/x.wav")), None);
    }

    #[test]
    fn folder_trails_round_trip() {
        let lib = sample_lib();
        for id in 0..to_u32(lib.folders.len()) {
            let (root, trail) = lib.folder_trail(id);
            assert_eq!(lib.folder_at(root, &trail), Some(id));
        }
        assert_eq!(lib.folder_at(0, &["Nope".to_owned()]), None);
    }

    #[test]
    fn set_tags_updates_counts_and_queries() {
        let mut entries = vec![entry(0, "top.wav", 10)];
        entries[0].mtime = 77;
        let mut lib = sample_lib();
        let top = (0..lib.len() as SampleId)
            .find(|&id| lib.rel_path(id) == "top.wav")
            .unwrap();
        assert_eq!(lib.analysis_key(top), (0, "top.wav", 10, 0));
        let pads = lib.group_count(Group::Pads);
        let mut tags = lib.tags(top);
        tags.kind = Kind::Loop;
        tags.categories = CategorySet::only(Category::Pad);
        tags.primary = Some(Category::Pad);
        lib.set_tags(&[(top, tags)]);
        assert_eq!(lib.tags(top), tags);
        assert_eq!(lib.kind_count(Kind::Loop), 2);
        assert_eq!(lib.group_count(Group::Pads), pads + 1);
        let mut out = Vec::new();
        lib.query(Scope::Group(Group::Pads), "", &mut out);
        assert!(out.contains(&top));

        let lib = Library::build(vec!["/r".into()], vec![true], entries);
        assert_eq!(lib.analysis_key(0), (0, "top.wav", 10, 77));
    }

    #[test]
    fn counts() {
        let lib = sample_lib();
        assert_eq!(lib.group_count(Group::Drums), 4);
        assert_eq!(lib.group_count(Group::Vocals), 1);
        assert_eq!(lib.kind_count(Kind::Loop), 1);
    }

    #[test]
    fn case_only_differences_stay_contiguous() {
        let entries = vec![
            entry(0, "kicks/a.wav", 1),
            entry(0, "Kicks/b.wav", 1),
            entry(0, "kicks/c.wav", 1),
        ];
        let lib = Library::build(vec!["/r".into()], vec![true], entries);
        let root = lib.folder(lib.root_folder(0));
        assert_eq!(root.children.len(), 2);
        let total: u32 = root
            .children
            .iter()
            .map(|&c| lib.folder(c).samples.len() as u32)
            .sum();
        assert_eq!(total, 3);
    }

    #[test]
    fn empty_library() {
        let lib = Library::build(vec!["/r".into()], vec![false], Vec::new());
        let mut out = vec![1, 2];
        lib.query(Scope::All, "", &mut out);
        assert!(out.is_empty());
        assert!(!lib.is_online(0));
        assert_eq!(lib.folder(lib.root_folder(0)).samples, 0..0);
    }
}

/// `cargo test --release -- --ignored --nocapture` prints timings for a
/// library the size of a big real one.
#[cfg(test)]
mod perf {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore = "timing report, run on demand"]
    fn large_library() {
        let words = [
            "Kick",
            "Snare",
            "Hat",
            "Clap",
            "Synth Loop",
            "Bass",
            "Vox",
            "Riser",
            "Perc",
            "Pad",
        ];
        let entries: Vec<Entry> = (0..155_000_u32)
            .map(|i| Entry {
                root: 0,
                rel_path: format!(
                    "Pack {:03}/{} Folder {}/MICK_{}_{:05}_{}bpm.wav",
                    i % 400,
                    words[(i % 10) as usize],
                    i % 7,
                    words[(i / 10 % 10) as usize],
                    i,
                    90 + i % 60
                ),
                size: u64::from(i) * 37 % 900_000,
                mtime: 0,
            })
            .collect();

        let t = Instant::now();
        let lib = Library::build(vec!["/lib".into()], vec![true], entries);
        println!(
            "build: {:?} ({} samples, {} folders)",
            t.elapsed(),
            lib.len(),
            lib.folders.len()
        );

        let mut out = Vec::new();
        for q in ["", "snare", "kick 120", "zzz"] {
            let t = Instant::now();
            lib.query(Scope::All, q, &mut out);
            println!("query {q:?}: {:?} -> {}", t.elapsed(), out.len());
        }
        let t = Instant::now();
        lib.sort(&mut out, SortKey::Size, false);
        lib.query(Scope::All, "", &mut out);
        lib.sort(&mut out, SortKey::Size, true);
        println!("sort all by size: {:?}", t.elapsed());
        let bytes = lib.paths.len()
            + lib.names_lower.len()
            + lib.samples.len() * std::mem::size_of::<Sample>()
            + lib.name_rank.len() * 4
            + lib.favorites.len();
        println!("approx index memory: {:.1} MB", bytes as f64 / 1e6);
    }
}
