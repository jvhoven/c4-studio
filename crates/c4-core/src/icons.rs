//! Icon packs. An element's `icon` is "pack/name", e.g. "aws/lambda".
//!
//! A pack is a folder of SVG files (the file name without `.svg` is the
//! icon name) plus an optional `pack.json` with a title. Packs are looked up,
//! first match wins, in:
//!
//! 1. `.c4-icons/` next to the model file (travels with the model),
//! 2. the folder in `$C4_ICONS_DIR`,
//! 3. the user's data folder: `c4studio/icons` under `%APPDATA%` on Windows,
//!    `~/Library/Application Support` on macOS, `~/.local/share` on Linux,
//!
//! plus the built-in `c4` pack. Vendor sets such as the AWS, Azure and Google
//! Cloud architecture icons are imported with [`import_pack`] from the zip
//! their owners publish (unzipped first), since their terms don't allow
//! bundling them here.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

pub const LOCAL_DIR: &str = ".c4-icons";

#[derive(Clone, Debug)]
pub enum IconSource {
    Builtin(&'static str),
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Icon {
    /// "pack/name"
    pub id: String,
    pub name: String,
    pub source: IconSource,
}

impl Icon {
    pub fn svg_bytes(&self) -> Option<Vec<u8>> {
        match &self.source {
            IconSource::Builtin(svg) => Some(svg.as_bytes().to_vec()),
            IconSource::File(path) => std::fs::read(path).ok(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct IconPack {
    pub id: String,
    pub title: String,
    /// None for the built-in pack.
    pub dir: Option<PathBuf>,
    pub icons: Vec<Icon>,
}

#[derive(Serialize, Deserialize, Default)]
struct PackMeta {
    #[serde(default)]
    title: String,
    #[serde(default)]
    source: String,
}

#[derive(Clone, Debug, Default)]
pub struct IconIndex {
    pub packs: Vec<IconPack>,
    by_id: HashMap<String, (usize, usize)>,
}

/// Folders searched for packs, most specific first.
pub fn search_dirs(model_path: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![];
    if let Some(dir) = model_path.and_then(|p| p.parent()) {
        let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
        dirs.push(dir.join(LOCAL_DIR));
    }
    if let Some(env) = std::env::var_os("C4_ICONS_DIR") {
        dirs.push(PathBuf::from(env));
    }
    if let Some(user) = user_dir() {
        dirs.push(user);
    }
    dirs
}

pub fn user_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("c4studio").join("icons"))
}

impl IconIndex {
    pub fn load(model_path: Option<&Path>) -> Self {
        let mut packs = vec![builtin_pack()];
        for dir in search_dirs(model_path) {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            found.sort();
            for pack_dir in found {
                let id = pack_dir.file_name().unwrap().to_string_lossy().to_lowercase();
                if packs.iter().any(|p| p.id == id) {
                    continue;
                }
                let meta: PackMeta = std::fs::read_to_string(pack_dir.join("pack.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                let mut icons: Vec<Icon> = std::fs::read_dir(&pack_dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("svg")))
                    .map(|p| {
                        let name = p.file_stem().unwrap().to_string_lossy().to_lowercase();
                        Icon { id: format!("{id}/{name}"), name, source: IconSource::File(p) }
                    })
                    .collect();
                icons.sort_by(|a, b| a.name.cmp(&b.name));
                if icons.is_empty() {
                    continue;
                }
                let title = if meta.title.is_empty() { id.clone() } else { meta.title };
                packs.push(IconPack { id, title, dir: Some(pack_dir), icons });
            }
        }
        let mut by_id = HashMap::new();
        for (p, pack) in packs.iter().enumerate() {
            for (i, icon) in pack.icons.iter().enumerate() {
                by_id.insert(icon.id.clone(), (p, i));
            }
        }
        Self { packs, by_id }
    }

    pub fn get(&self, id: &str) -> Option<&Icon> {
        let (p, i) = self.by_id.get(&id.to_lowercase())?;
        Some(&self.packs[*p].icons[*i])
    }

    /// Icons whose id contains every word of `query`, best matches first.
    pub fn search(&self, query: &str, pack: Option<&str>, limit: usize) -> Vec<&Icon> {
        let q = query.to_lowercase();
        let words: Vec<&str> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let mut hits: Vec<(i32, &Icon)> = self
            .packs
            .iter()
            .filter(|p| pack.is_none_or(|want| p.id.eq_ignore_ascii_case(want)))
            .flat_map(|p| p.icons.iter())
            .filter_map(|icon| {
                if words.iter().any(|w| !icon.id.contains(w)) {
                    return None;
                }
                let score = if icon.name == q.replace(' ', "-") {
                    0
                } else if words.first().is_some_and(|w| icon.name.starts_with(w)) {
                    1
                } else {
                    2
                };
                Some((score * 1000 + icon.name.len() as i32, icon))
            })
            .collect();
        hits.sort_by_key(|(s, i)| (*s, i.id.clone()));
        hits.into_iter().take(limit).map(|(_, i)| i).collect()
    }
}

impl IconIndex {
    /// Icons whose names are spelled closest to `name` (for typos).
    pub fn closest(&self, name: &str, pack: Option<&str>, limit: usize) -> Vec<&Icon> {
        let name = name.to_lowercase();
        let budget = (name.len() / 3).max(2);
        let mut hits: Vec<(usize, &Icon)> = self
            .packs
            .iter()
            .filter(|p| pack.is_none_or(|want| p.id.eq_ignore_ascii_case(want)))
            .flat_map(|p| p.icons.iter())
            .map(|i| (edit_distance(&name, &i.name), i))
            .filter(|(d, _)| *d <= budget)
            .collect();
        hits.sort_by_key(|(d, i)| (*d, i.id.clone()));
        hits.into_iter().take(limit).map(|(_, i)| i).collect()
    }
}

pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != *cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Turns a vendor file name into a short icon name:
/// "Arch_Amazon-Simple-Storage-Service_48.svg" -> "simple-storage-service",
/// "Res_AWS-Lambda_Lambda-Function_48_Light.svg" -> "lambda-lambda-function".
pub fn normalize_name(stem: &str) -> String {
    let mut s = stem.to_lowercase();
    // Azure: "10021-icon-service-Virtual-Machine".
    if let Some(pos) = s.find("-icon-service-")
        && s[..pos].chars().all(|c| c.is_ascii_digit())
    {
        s = s[pos + "-icon-service-".len()..].to_string();
    }
    for prefix in ["arch-category_", "arch_", "res_", "icon-service-", "icon-"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = if prefix == "arch-category_" { format!("category-{rest}") } else { rest.to_string() };
            break;
        }
    }
    let words: Vec<String> = s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter(|w| !matches!(*w, "16" | "24" | "32" | "48" | "64" | "light" | "dark" | "bg"))
        .map(str::to_string)
        .collect();
    let mut words = words.as_slice();
    while let [first, rest @ ..] = words
        && matches!(first.as_str(), "amazon" | "aws" | "azure" | "google" | "cloud" | "gcp" | "microsoft")
        && !rest.is_empty()
    {
        words = rest;
    }
    words.join("-")
}

/// How much to prefer one vendor file over another with the same name:
/// 48px over other sizes, light variants (dark glyphs) over dark ones.
fn preference(path: &Path) -> i32 {
    let s = path.to_string_lossy().to_lowercase();
    let mut score = 0;
    if s.contains("48") {
        score += 4;
    } else if s.contains("64") {
        score += 3;
    } else if s.contains("32") {
        score += 2;
    }
    if s.contains("dark") {
        score -= 5;
    }
    score
}

pub struct ImportReport {
    pub pack: String,
    pub dir: PathBuf,
    pub imported: usize,
    pub skipped_duplicates: usize,
}

/// Copies every SVG under `src` (searched recursively) into
/// `dest_root/<pack>/`, with names shortened by [`normalize_name`].
pub fn import_pack(src: &Path, dest_root: &Path, pack: &str, title: Option<&str>) -> Result<ImportReport> {
    if !src.is_dir() {
        bail!("{} isn't a folder. Unzip the icon package first and pass the folder.", src.display());
    }
    let pack = pack.trim().to_lowercase();
    if pack.is_empty() || pack.contains(['/', '\\']) {
        bail!("pack names are a single word, like aws");
    }
    let mut svgs = vec![];
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).with_context(|| format!("couldn't read {}", dir.display()))?.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("svg")) {
                svgs.push(p);
            }
        }
    }
    if svgs.is_empty() {
        bail!("no .svg files under {}", src.display());
    }
    let mut chosen: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut dupes = 0;
    for p in svgs {
        let name = normalize_name(&p.file_stem().unwrap().to_string_lossy());
        if name.is_empty() {
            continue;
        }
        match chosen.get(&name) {
            Some(existing) => {
                dupes += 1;
                if preference(&p) > preference(existing) {
                    chosen.insert(name, p);
                }
            }
            None => {
                chosen.insert(name, p);
            }
        }
    }
    let dest = dest_root.join(&pack);
    std::fs::create_dir_all(&dest).with_context(|| format!("couldn't create {}", dest.display()))?;
    for (name, p) in &chosen {
        std::fs::copy(p, dest.join(format!("{name}.svg"))).with_context(|| format!("couldn't copy {}", p.display()))?;
    }
    let meta = PackMeta {
        title: title.map(str::to_string).unwrap_or_else(|| pack.to_uppercase()),
        source: src.display().to_string(),
    };
    std::fs::write(dest.join("pack.json"), serde_json::to_string_pretty(&meta)?)?;
    Ok(ImportReport { pack, dir: dest, imported: chosen.len(), skipped_duplicates: dupes })
}

// ----- the built-in pack ---------------------------------------------------
// Simple line icons drawn for this project, for the common building blocks.

macro_rules! icon {
    ($body:expr) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="48" height="48" fill="none" stroke="#1d3a66" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">"##,
            $body,
            "</svg>"
        )
    };
}

pub const BUILTIN: &[(&str, &str)] = &[
    ("api", icon!(r##"<path d="M8 4c-2 0-2 1.5-2 3v2c0 1.5-1 2.5-2.5 3 1.5.5 2.5 1.5 2.5 3v2c0 1.5 0 3 2 3"/><path d="M16 4c2 0 2 1.5 2 3v2c0 1.5 1 2.5 2.5 3-1.5.5-2.5 1.5-2.5 3v2c0 1.5 0 3-2 3"/><circle cx="12" cy="12" r="1" fill="#1d3a66"/>"##)),
    ("browser", icon!(r##"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 8.5h18"/><circle cx="6" cy="6.3" r=".6" fill="#1d3a66"/><circle cx="8.3" cy="6.3" r=".6" fill="#1d3a66"/>"##)),
    ("cache", icon!(r##"<path d="M13 3 6 13.5h5.5L10.5 21 18 10.5h-5.5L13 3z"/>"##)),
    ("cloud", icon!(r##"<path d="M7 18.5h10a4 4 0 0 0 .6-8 5.5 5.5 0 0 0-10.7 1.2A3.4 3.4 0 0 0 7 18.5z"/>"##)),
    ("container", icon!(r##"<path d="M12 3 20 7.5v9L12 21l-8-4.5v-9L12 3z"/><path d="m4 7.5 8 4.5 8-4.5M12 12v9"/>"##)),
    ("database", icon!(r##"<ellipse cx="12" cy="5.5" rx="7" ry="2.5"/><path d="M5 5.5v13c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5v-13"/><path d="M5 12c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5"/>"##)),
    ("desktop", icon!(r##"<rect x="3" y="4" width="18" height="12" rx="1.5"/><path d="M9 20h6M12 16v4"/>"##)),
    ("email", icon!(r##"<rect x="3" y="5.5" width="18" height="13" rx="2"/><path d="m3.5 7 8.5 6 8.5-6"/>"##)),
    ("events", icon!(r##"<circle cx="12" cy="12" r="2.2"/><path d="M7.5 7.5a6.4 6.4 0 0 0 0 9M16.5 7.5a6.4 6.4 0 0 1 0 9M4.8 4.8a10.2 10.2 0 0 0 0 14.4M19.2 4.8a10.2 10.2 0 0 1 0 14.4"/>"##)),
    ("function", icon!(r##"<path d="M6 20c3 0 4.5-2 5.5-6l1.5-6c.8-3 2-4 4-4"/><path d="M8 10h8"/>"##)),
    ("gateway", icon!(r##"<path d="M4 12h6M14 12h6"/><path d="m17 9 3 3-3 3M7 9l-3 3 3 3"/><rect x="10" y="7" width="4" height="10" rx="1"/>"##)),
    ("key", icon!(r##"<circle cx="8" cy="15" r="4"/><path d="m11 12 8-8M16 7l2 2M14 9l2 2"/>"##)),
    ("load-balancer", icon!(r##"<circle cx="12" cy="5" r="2"/><circle cx="5" cy="19" r="2"/><circle cx="12" cy="19" r="2"/><circle cx="19" cy="19" r="2"/><path d="M12 7v10M12 9.5 5.6 17M12 9.5l6.4 7.5"/>"##)),
    ("lock", icon!(r##"<rect x="5" y="10.5" width="14" height="10" rx="2"/><path d="M8 10.5V8a4 4 0 0 1 8 0v2.5"/><circle cx="12" cy="15.5" r="1.2" fill="#1d3a66"/>"##)),
    ("logs", icon!(r##"<path d="M6 3h9l4 4v14H6z"/><path d="M15 3v4h4M9 11h7M9 14.5h7M9 18h4"/>"##)),
    ("metrics", icon!(r##"<path d="M4 20h16"/><path d="M7 20v-6M11 20V9M15 20v-8M19 20V5"/>"##)),
    ("mobile", icon!(r##"<rect x="7" y="2.5" width="10" height="19" rx="2"/><path d="M11 18.5h2"/>"##)),
    ("queue", icon!(r##"<rect x="3" y="8" width="4.5" height="8" rx="1"/><rect x="9.75" y="8" width="4.5" height="8" rx="1"/><rect x="16.5" y="8" width="4.5" height="8" rx="1"/><path d="M5 5h13l-2-2M19 19H6l2 2"/>"##)),
    ("search", icon!(r##"<circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5.5 5.5"/>"##)),
    ("server", icon!(r##"<rect x="4" y="3.5" width="16" height="7" rx="1.5"/><rect x="4" y="13.5" width="16" height="7" rx="1.5"/><path d="M8 7h.01M8 17h.01M12 7h4M12 17h4"/>"##)),
    ("settings", icon!(r##"<circle cx="12" cy="12" r="3"/><path d="M12 3v2.5M12 18.5V21M3 12h2.5M18.5 12H21M5.6 5.6l1.8 1.8M16.6 16.6l1.8 1.8M5.6 18.4l1.8-1.8M16.6 7.4l1.8-1.8"/>"##)),
    ("shield", icon!(r##"<path d="M12 3 19 6v5.5c0 4.5-3 8-7 9.5-4-1.5-7-5-7-9.5V6l7-3z"/><path d="m9 12 2 2 4-4"/>"##)),
    ("storage", icon!(r##"<path d="M4 7h16l-1.6 12.2a2 2 0 0 1-2 1.8H7.6a2 2 0 0 1-2-1.8L4 7z"/><ellipse cx="12" cy="7" rx="8" ry="2.5"/>"##)),
    ("terminal", icon!(r##"<rect x="3" y="4.5" width="18" height="15" rx="2"/><path d="m7 10 3 2.5L7 15M12.5 15H17"/>"##)),
    ("user", icon!(r##"<circle cx="12" cy="8" r="3.8"/><path d="M4.5 20.5c.8-4 3.8-6 7.5-6s6.7 2 7.5 6"/>"##)),
    ("worker", icon!(r##"<circle cx="12" cy="12" r="7.5"/><path d="M12 7.5V12l3 2"/>"##)),
];

fn builtin_pack() -> IconPack {
    IconPack {
        id: "c4".into(),
        title: "C4 Studio basics".into(),
        dir: None,
        icons: BUILTIN
            .iter()
            .map(|(name, svg)| Icon { id: format!("c4/{name}"), name: name.to_string(), source: IconSource::Builtin(svg) })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_vendor_names() {
        assert_eq!(normalize_name("Arch_Amazon-Simple-Storage-Service_48"), "simple-storage-service");
        assert_eq!(normalize_name("Arch_AWS-Lambda_64"), "lambda");
        assert_eq!(normalize_name("Res_Amazon-DynamoDB_Table_48_Light"), "dynamodb-table");
        assert_eq!(normalize_name("Arch-Category_Compute_48"), "category-compute");
        assert_eq!(normalize_name("10021-icon-service-Virtual-Machine"), "virtual-machine");
        assert_eq!(normalize_name("Cloud_Run"), "run");
    }

    #[test]
    fn imports_and_finds_a_pack() {
        let root = std::env::temp_dir().join(format!("c4-icons-{}", std::process::id()));
        let src = root.join("src/Arch_Compute/48");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(root.join("src/Arch_Compute/64")).unwrap();
        std::fs::write(src.join("Arch_AWS-Lambda_48.svg"), BUILTIN[0].1).unwrap();
        std::fs::write(root.join("src/Arch_Compute/64/Arch_AWS-Lambda_64.svg"), BUILTIN[1].1).unwrap();
        let model = root.join("model.c4.json");
        let report = import_pack(&root.join("src"), &root.join(LOCAL_DIR), "aws", Some("AWS")).unwrap();
        assert_eq!((report.imported, report.skipped_duplicates), (1, 1));
        // The 48px version wins.
        assert_eq!(std::fs::read_to_string(root.join(".c4-icons/aws/lambda.svg")).unwrap(), BUILTIN[0].1);
        let index = IconIndex::load(Some(&model));
        assert!(index.get("aws/lambda").is_some());
        assert!(index.get("c4/database").is_some());
        assert_eq!(index.search("lambda", None, 5)[0].id, "aws/lambda");
        assert!(index.search("data", Some("c4"), 5).iter().any(|i| i.id == "c4/database"));
        assert_eq!(index.closest("lamda", Some("aws"), 3)[0].id, "aws/lambda");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn builtin_icons_are_valid_svg_shaped() {
        for (name, svg) in BUILTIN {
            assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"), "{name}");
            assert_eq!(svg.matches('<').count(), svg.matches('>').count(), "{name}");
        }
    }
}
