//! Models folder scan (PLAN 7.1) and model name lookup (PLAN 5.2).
//! Layout follows llama-server router mode: a top-level `x.gguf` has id `x`; a sub-folder
//! (multimodal with `mmproj*.gguf`, or split shards) has id = folder name.
use crate::gguf::{Gguf, ModelMeta};
use crate::settings::Settings;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Model {
    pub id: String,
    /// The main file (first shard for split models).
    pub path: PathBuf,
    pub size_bytes: u64,
    pub mmproj: Option<PathBuf>,
    pub meta: Option<ModelMeta>,
    /// Header read error, if any. The model is still listed.
    pub error: Option<String>,
}

/// Short names for the suggested models, by id (`app/src/lib/catalog.ts` has the same names; a test checks it).
/// A name the user saved comes first.
const NAMES: &[(&str, &str)] = &[
    ("granite-4.0-h-tiny-Q4_K_M", "Granite Tiny 7B"),
    ("Qwen3-30B-A3B-Q4_K_M", "Qwen3 30B"),
    ("Nemotron-Labs-Cascade-3-30B-A3B.i1-IQ4_XS", "Nemotron 30B"),
    // The same model under another file name.
    ("Nemotron-Cascade-3-30B-A3B-i1-IQ4_XS", "Nemotron 30B"),
    ("Qwen3-VL-30B-A3B-Instruct", "Qwen3 Vision 30B"),
    ("Kimi-VL-A3B-Thinking-2506", "Kimi Vision 16B"),
    (
        "Huihui-granite-4.0-h-tiny-abliterated.i1-IQ4_XS",
        "Granite Tiny 7B Uncensored",
    ),
    (
        "huihui-ai_Huihui-gpt-oss-20b-BF16-abliterated-Q4_K_M",
        "GPT-OSS 20B Uncensored",
    ),
    (
        "Huihui-Qwen3-30B-A3B-Instruct-2507-abliterated.i1-IQ4_XS",
        "Qwen3 30B Uncensored",
    ),
    (
        "Cascade3-30B-A3B-Abliterated-IQ4_NL",
        "Nemotron 30B Uncensored",
    ),
    ("LFM2.5-8B-A1B-UD-IQ4_XS", "Liquid 8B"),
    // The bigger file that was suggested before.
    ("LFM2.5-8B-A1B-Q4_K_M", "Liquid 8B"),
    ("Ling-3.0-tiny-IQ4_XS", "Ling Tiny 8B"),
    ("LFM3-VL-2B", "Liquid Vision 2B"),
    ("gpt-oss-20b-Q4_K_M", "GPT-OSS 20B"),
    ("gemma-4-26B-A4B-it-qat", "Gemma 4 26B"),
    ("GLM-4.7-Flash-Q3_K_M", "GLM 4.7 Flash"),
    ("DeepSeek-V2-Lite-Chat.Q4_K_M", "DeepSeek Lite 16B"),
    (
        "Ling-3.0-tiny-Uncensored.i1-IQ4_XS",
        "Ling Tiny 8B Uncensored",
    ),
    (
        "PowerInfer_SmallThinker-4BA0.6B-Instruct-Q4_K_M",
        "SmallThinker 4B",
    ),
    (
        "Qwen3.5-2B-MoE-A1.3B-abliterated.i1-Q4_K_M",
        "Qwen3.5 2B Uncensored",
    ),
    (
        "LFM2.5-8B-A1B-Hermes-Agentic-Coder-Abliterated-v3.i1-IQ4_XS",
        "Liquid 8B Coder Uncensored",
    ),
    (
        "Huihui-Ling-mini-2.0-abliterated.i1-IQ4_XS",
        "Ling Mini 16B Uncensored",
    ),
    (
        "LFM2.5-24B-A2B-Uncensored-AD-IQ4_XS",
        "Liquid 24B Uncensored",
    ),
];

impl Model {
    pub fn moe(&self) -> bool {
        self.meta.as_ref().is_some_and(|m| m.moe)
    }

    pub fn display_name(&self, s: &Settings) -> String {
        // Not general.name: it is often wrong (Qwen3-30B says "Qwen3 30B Gptq Fp16").
        let known = || NAMES.iter().find(|(id, _)| *id == self.id).map(|n| n.1);
        s.display_name(&self.id)
            .or_else(known)
            .unwrap_or(&self.id)
            .to_string()
    }

    /// Context size Hey loads this model with: per-model setting, else the default, capped at the trained max.
    pub fn ctx(&self, s: &Settings) -> u32 {
        let want = s
            .models
            .get(&self.id)
            .and_then(|m| m.ctx)
            .unwrap_or(s.default_ctx);
        self.cap_ctx(want)
    }

    pub fn cap_ctx(&self, want: u32) -> u32 {
        match self.meta.as_ref().and_then(|m| m.context_length) {
            Some(max) if (want as u64) > max => max as u32,
            _ => want,
        }
    }

    /// RAM needed to load (PLAN 6.5): file size + f16 KV cache + 0.5 GB.
    pub fn ram_needed(&self, ctx: u32) -> u64 {
        let kv = self
            .meta
            .as_ref()
            .map_or(0, |m| m.kv_values_per_token * ctx as u64 * 2);
        self.size_bytes + kv + 512 * 1024 * 1024
    }
}

fn is_gguf(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
}

fn is_mmproj(p: &Path) -> bool {
    p.file_name().is_some_and(|n| {
        n.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("mmproj")
    })
}

/// `name-00002-of-00004` -> Some(2)
fn shard_index(stem: &str) -> Option<u32> {
    let parts: Vec<&str> = stem.rsplitn(4, '-').collect();
    if parts.len() == 4 && parts[1] == "of" && parts[0].len() == 5 && parts[2].len() == 5 {
        parts[2].parse().ok()
    } else {
        None
    }
}

fn file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

fn make(id: String, path: PathBuf, size_bytes: u64, mmproj: Option<PathBuf>) -> Model {
    let (meta, error) = match Gguf::read(&path) {
        Ok(g) => (Some(g.meta()), None),
        Err(e) => (None, Some(e)),
    };
    Model {
        id,
        path,
        size_bytes,
        mmproj,
        meta,
        error,
    }
}

pub fn scan(dir: &Path) -> Vec<Model> {
    let mut out = Vec::new();
    for p in sorted_entries(dir) {
        if p.is_dir() {
            let files: Vec<PathBuf> = sorted_entries(&p)
                .into_iter()
                .filter(|f| is_gguf(f))
                .collect();
            let mmproj = files.iter().find(|f| is_mmproj(f)).cloned();
            let mains: Vec<&PathBuf> = files.iter().filter(|f| !is_mmproj(f)).collect();
            let first = mains
                .iter()
                .find(|f| {
                    shard_index(&f.file_stem().unwrap_or_default().to_string_lossy()) == Some(1)
                })
                .or(mains.first());
            if let Some(first) = first {
                let size = files.iter().map(|f| file_size(f)).sum();
                let id = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                out.push(make(id, (*first).clone(), size, mmproj));
            }
        } else if is_gguf(&p) && !is_mmproj(&p) {
            let id = p
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            out.push(make(id, p.clone(), file_size(&p), None));
        }
    }
    out
}

/// Finds a model by stable id, display name, or a unique start of either (`nemotron`). Case is ignored.
pub fn resolve<'a>(models: &'a [Model], s: &Settings, name: &str) -> Option<&'a Model> {
    let names: Vec<[String; 2]> = models
        .iter()
        .map(|m| [m.id.clone(), m.display_name(s)])
        .collect();
    resolve_index(&names, name).map(|i| &models[i])
}

/// The same rule on plain (id, display name) pairs; the CLI uses it on the /v1/models list.
pub fn resolve_index(names: &[[String; 2]], name: &str) -> Option<usize> {
    let n = name.trim().to_lowercase();
    if n.is_empty() {
        return None;
    }
    let low = |p: &[String; 2]| [p[0].to_lowercase(), p[1].to_lowercase()];
    if let Some(i) = names.iter().position(|p| low(p).contains(&n)) {
        return Some(i);
    }
    let hits: Vec<usize> = (0..names.len())
        .filter(|&i| low(&names[i]).iter().any(|x| x.starts_with(&n)))
        .collect();
    if hits.len() == 1 { Some(hits[0]) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gguf::testutil::model;

    /// Each suggested model in catalog.ts has its short name here too.
    #[test]
    fn names_match_the_catalog() {
        let ts = include_str!("../../../app/src/lib/catalog.ts");
        let ts = ts.split("IMAGE_CATALOG").next().unwrap();
        let field = |block: &str, key: &str| {
            let at = block.find(&format!("\n    {key}: \""))? + key.len() + 8;
            block[at..].split('"').next().map(String::from)
        };
        let mut n = 0;
        for block in ts.split("\n  {").skip(1) {
            let (name, file) = (field(block, "name").unwrap(), field(block, "file").unwrap());
            let id = field(block, "folder").unwrap_or(file.trim_end_matches(".gguf").into());
            assert!(
                NAMES.contains(&(id.as_str(), name.as_str())),
                "{id} = {name}"
            );
            n += 1;
        }
        assert_eq!(n + 2, NAMES.len()); // + the second file names of Nemotron and Liquid 8B
    }

    #[test]
    fn scan_layout_and_resolve() {
        let d = std::env::temp_dir().join(format!("hey-models-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Vision-A3B-Q4")).unwrap();
        std::fs::create_dir_all(d.join("Big-Split")).unwrap();
        std::fs::write(
            d.join("Nemotron-Cascade-3-30B.gguf"),
            model("nemotron_h_moe", 8, "enable_thinking"),
        )
        .unwrap();
        std::fs::write(
            d.join("granite-tiny.gguf"),
            model("granitehybrid", 8, "tools"),
        )
        .unwrap();
        std::fs::write(d.join("dense.gguf"), model("llama", 0, "")).unwrap();
        std::fs::write(d.join("mmproj-stray.gguf"), b"x").unwrap();
        std::fs::write(
            d.join("Vision-A3B-Q4").join("Vision-A3B-Q4.gguf"),
            model("qwen3vlmoe", 8, ""),
        )
        .unwrap();
        std::fs::write(d.join("Vision-A3B-Q4").join("mmproj-F16.gguf"), b"xx").unwrap();
        std::fs::write(d.join("Big-Split").join("Big-00002-of-00002.gguf"), b"yy").unwrap();
        std::fs::write(
            d.join("Big-Split").join("Big-00001-of-00002.gguf"),
            model("x", 8, ""),
        )
        .unwrap();
        std::fs::write(d.join("broken.gguf"), b"GGUF\x03").unwrap();

        let ms = scan(&d);
        let ids: Vec<&str> = ms.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "Big-Split",
                "Nemotron-Cascade-3-30B",
                "Vision-A3B-Q4",
                "broken",
                "dense",
                "granite-tiny"
            ]
        );
        let v = ms.iter().find(|m| m.id == "Vision-A3B-Q4").unwrap();
        assert!(v.mmproj.is_some());
        let b = ms.iter().find(|m| m.id == "Big-Split").unwrap();
        assert!(b.path.ends_with("Big-00001-of-00002.gguf"));
        assert!(
            ms.iter()
                .find(|m| m.id == "broken")
                .unwrap()
                .error
                .is_some()
        );
        assert!(!ms.iter().find(|m| m.id == "dense").unwrap().moe());

        let mut s = Settings::default();
        assert_eq!(
            resolve(&ms, &s, "nemotron").unwrap().id,
            "Nemotron-Cascade-3-30B"
        );
        assert_eq!(resolve(&ms, &s, "GRANITE-TINY").unwrap().id, "granite-tiny");
        assert!(
            resolve(&ms, &s, "b").is_none(),
            "ambiguous: Big-Split, broken"
        );
        s.models
            .entry("granite-tiny".into())
            .or_default()
            .display_name = Some("Granite Tiny".into());
        assert_eq!(resolve(&ms, &s, "granite tiny").unwrap().id, "granite-tiny");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn shard_names() {
        assert_eq!(shard_index("Kimi-UD-IQ1_S-00001-of-00006"), Some(1));
        assert_eq!(shard_index("Qwen3-30B-A3B-Q4_K_M"), None);
    }
}

/// Real files on this PC: `cargo test -p hey-core -- --ignored real_models --nocapture`.
#[cfg(test)]
mod real {
    #[test]
    #[ignore]
    fn real_models() {
        let dir = std::env::var("HEY_TEST_MODELS").unwrap_or(r"D:\LLMTest\models".into());
        for m in super::scan(std::path::Path::new(&dir)) {
            let t = std::time::Instant::now();
            let g = crate::gguf::Gguf::read(&m.path).unwrap();
            let ms = t.elapsed().as_millis();
            let meta = g.meta();
            println!(
                "{} | {} ms | arch={} moe={} experts={}/{} params={}B active={:.1}B quant={:?} ctx={:?} thinking={:?} tools={} kv/tok={} name={:?} label={:?}",
                m.id,
                ms,
                meta.arch,
                meta.moe,
                meta.expert_used_count,
                meta.expert_count,
                meta.total_params / 1_000_000_000,
                meta.active_params as f64 / 1e9,
                meta.quant,
                meta.context_length,
                meta.thinking,
                meta.tools,
                meta.kv_values_per_token,
                meta.name,
                meta.size_label
            );
            assert!(ms < 200, "{} took {ms} ms", m.id);
            assert!(meta.moe);
        }
    }
}
