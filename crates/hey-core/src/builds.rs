//! Which engine build runs (PLAN 9). Downloaded builds live next to the bundled one:
//! `engine\\llama-b13604\\`, chosen in `engine\\builds.json`. Only build names are saved, never full
//! paths, so the portable folder can move.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The builds that `build.bat` bundles (the same tags as in scripts\\common.ps1; a test checks it).
pub const LLAMA_PIN: &str = "b13526";
pub const SD_PIN: &str = "master-1282-96eeca1";

/// `None` = the bundled build.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pick {
    pub now: Option<String>,
    /// The build before the last switch, for one-click rollback.
    pub before: Option<String>,
    pub can_roll_back: bool,
}

pub fn read(root: &Path) -> BTreeMap<String, Pick> {
    std::fs::read_to_string(root.join("builds.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Write to a temp file, then rename, so a crash never leaves half a file.
pub fn save(root: &Path, kind: &str, pick: &Pick) -> Result<(), String> {
    let mut all = read(root);
    all.insert(kind.into(), pick.clone());
    let (tmp, dest) = (root.join("builds.json.tmp"), root.join("builds.json"));
    std::fs::create_dir_all(root)
        .and_then(|_| std::fs::write(&tmp, serde_json::to_string_pretty(&all).unwrap_or_default()))
        .and_then(|_| std::fs::rename(&tmp, &dest))
        .map_err(|e| format!("Cannot write {}: {e}", dest.display()))
}

pub fn dir_of(root: &Path, kind: &str, tag: &str) -> PathBuf {
    root.join(format!("{kind}-{tag}"))
}

/// The folder of the chosen downloaded build. None = use the bundled one (also when the folder is gone).
pub fn chosen(root: &Path, kind: &str) -> Option<PathBuf> {
    let tag = read(root).remove(kind)?.now?;
    Some(dir_of(root, kind, &tag)).filter(|d| d.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_by_name_and_a_missing_folder_means_bundled() {
        let root = std::env::temp_dir().join(format!("hey-builds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(chosen(&root, "llama"), None);
        let p = Pick {
            now: Some("b2".into()),
            ..Pick::default()
        };
        save(&root, "llama", &p).unwrap();
        assert_eq!(chosen(&root, "llama"), None, "folder is gone");
        std::fs::create_dir_all(root.join("llama-b2")).unwrap();
        assert_eq!(chosen(&root, "llama"), Some(root.join("llama-b2")));
        assert_eq!(chosen(&root, "sd"), None);
        let text = std::fs::read_to_string(root.join("builds.json")).unwrap();
        assert!(
            !text.contains(':') || !text.contains("Temp"),
            "no full path: {text}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn pins_match_the_build_script() {
        let ps = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/common.ps1");
        let ps = std::fs::read_to_string(ps).unwrap();
        for tag in [LLAMA_PIN, SD_PIN] {
            assert!(
                ps.contains(&format!("'{tag}'")),
                "{tag} is not in common.ps1"
            );
        }
    }
}
