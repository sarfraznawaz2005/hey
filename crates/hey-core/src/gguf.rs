//! GGUF metadata reader (PLAN 7.2). Reads the header and the tensor table only, never tensor data.
//! Big arrays (the tokenizer vocab) are skipped with seeks, so a 18 GB file reads in milliseconds.
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Uint(u64),
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    /// Small integer arrays only (for example per-layer head counts).
    IntArray(Vec<i64>),
    /// Arrays we skip (vocab, merges). We keep the length.
    Skipped(u64),
}

impl Value {
    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Value::Uint(v) => Some(v),
            Value::Int(v) if v >= 0 => Some(v as u64),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

pub struct Gguf {
    pub kv: HashMap<String, Value>,
    /// (name, element count)
    pub tensors: Vec<(String, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Thinking {
    None,
    Toggle,
    Effort,
    AlwaysOn,
}

/// What Hey shows and checks for a model, before a load.
#[derive(Debug, Clone, Serialize)]
pub struct ModelMeta {
    pub arch: String,
    pub moe: bool,
    pub expert_count: u64,
    pub expert_used_count: u64,
    pub size_label: Option<String>,
    pub total_params: u64,
    pub active_params: u64,
    pub quant: Option<String>,
    pub context_length: Option<u64>,
    pub layers: u64,
    /// Sum over layers of KV heads x (key+value length). Used for the KV cache RAM estimate.
    pub kv_values_per_token: u64,
    pub thinking: Thinking,
    /// The Qwen3 template: thinking off writes an empty think block, but old answers lose it.
    #[serde(skip)]
    pub drops_empty_think: bool,
    /// The Granite 3.x template: takes tools, but never writes a tool call.
    #[serde(skip)]
    pub no_tool_format: bool,
    pub tools: bool,
    pub license: Option<String>,
    pub organization: Option<String>,
    pub base_model: Option<String>,
    pub name: Option<String>,
}

const MAX_STR: u64 = 64 * 1024 * 1024;
const KEEP_INT_ARRAY: u64 = 4096;

fn err<T>(msg: impl Into<String>) -> Result<T, String> {
    Err(msg.into())
}

struct R<T: Read + Seek>(T);

impl<T: Read + Seek> R<T> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut b = [0u8; N];
        self.0
            .read_exact(&mut b)
            .map_err(|e| format!("file ends early or cannot be read ({e})"))?;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }
    fn skip(&mut self, n: u64) -> Result<(), String> {
        // Small skips read through the buffer: a seek on BufReader drops its buffer, and the vocab has 100k+ strings.
        if n <= 64 * 1024 {
            let got = std::io::copy(&mut (&mut self.0).take(n), &mut std::io::sink())
                .map_err(|e| e.to_string())?;
            return if got == n {
                Ok(())
            } else {
                err("file ends early")
            };
        }
        self.0
            .seek(SeekFrom::Current(n as i64))
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    fn string(&mut self) -> Result<String, String> {
        let len = self.u64()?;
        if len > MAX_STR {
            return err("string too long, file is corrupt");
        }
        let mut b = vec![0u8; len as usize];
        self.0
            .read_exact(&mut b)
            .map_err(|e| format!("file ends early ({e})"))?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    fn skip_string(&mut self) -> Result<(), String> {
        let len = self.u64()?;
        if len > MAX_STR {
            return err("string too long, file is corrupt");
        }
        self.skip(len)
    }
    fn scalar_size(t: u32) -> Option<u64> {
        Some(match t {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            _ => return None,
        })
    }
    fn int(&mut self, t: u32) -> Result<Value, String> {
        Ok(match t {
            0 => Value::Uint(self.bytes::<1>()?[0] as u64),
            1 => Value::Int(self.bytes::<1>()?[0] as i8 as i64),
            2 => Value::Uint(u16::from_le_bytes(self.bytes()?) as u64),
            3 => Value::Int(i16::from_le_bytes(self.bytes()?) as i64),
            4 => Value::Uint(self.u32()? as u64),
            5 => Value::Int(i32::from_le_bytes(self.bytes()?) as i64),
            6 => Value::Float(f32::from_le_bytes(self.bytes()?) as f64),
            7 => Value::Bool(self.bytes::<1>()?[0] != 0),
            8 => Value::Str(self.string()?),
            10 => Value::Uint(self.u64()?),
            11 => Value::Int(i64::from_le_bytes(self.bytes()?)),
            12 => Value::Float(f64::from_le_bytes(self.bytes()?)),
            _ => return err(format!("unknown value type {t}, file is corrupt")),
        })
    }
    fn value(&mut self, t: u32) -> Result<Value, String> {
        if t != 9 {
            return self.int(t);
        }
        let et = self.u32()?;
        let n = self.u64()?;
        let is_int = matches!(et, 0..=5 | 10 | 11);
        if is_int && n <= KEEP_INT_ARRAY {
            let mut v = Vec::with_capacity(n as usize);
            for _ in 0..n {
                match self.int(et)? {
                    Value::Uint(x) => v.push(x as i64),
                    Value::Int(x) => v.push(x),
                    _ => unreachable!(),
                }
            }
            return Ok(Value::IntArray(v));
        }
        if let Some(sz) = Self::scalar_size(et) {
            self.skip(n.checked_mul(sz).ok_or("array too big, file is corrupt")?)?;
        } else if et == 8 {
            for _ in 0..n {
                self.skip_string()?;
            }
        } else {
            return err("nested arrays are not supported");
        }
        Ok(Value::Skipped(n))
    }
}

impl Gguf {
    pub fn read(path: &Path) -> Result<Gguf, String> {
        let f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(BufReader::with_capacity(1 << 20, f))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse<T: Read + Seek>(src: T) -> Result<Gguf, String> {
        let mut r = R(src);
        if &r.bytes::<4>().map_err(|_| "not a GGUF file")? != b"GGUF" {
            return err("not a GGUF file");
        }
        let version = r.u32()?;
        if !(2..=3).contains(&version) {
            return err(format!("GGUF version {version} is not supported"));
        }
        let n_tensors = r.u64()?;
        let n_kv = r.u64()?;
        if n_kv > 1_000_000 || n_tensors > 10_000_000 {
            return err("header counts are too big, file is corrupt");
        }
        let mut kv = HashMap::new();
        for _ in 0..n_kv {
            let key = r.string()?;
            let t = r.u32()?;
            kv.insert(key, r.value(t)?);
        }
        let mut tensors = Vec::with_capacity(n_tensors as usize);
        for _ in 0..n_tensors {
            let name = r.string()?;
            let dims = r.u32()?;
            if dims > 8 {
                return err("tensor has too many dimensions, file is corrupt");
            }
            let mut count = 1u64;
            for _ in 0..dims {
                count = count.saturating_mul(r.u64()?);
            }
            r.bytes::<12>()?; // type + offset (read, not seek, so a cut file is an error)
            tensors.push((name, count));
        }
        Ok(Gguf { kv, tensors })
    }

    fn get(&self, k: &str) -> Option<&Value> {
        self.kv.get(k)
    }
    fn str(&self, k: &str) -> Option<String> {
        self.get(k).and_then(|v| v.as_str()).map(String::from)
    }
    fn num(&self, k: &str) -> Option<u64> {
        self.get(k).and_then(|v| v.as_u64())
    }

    /// False: the file does not say how a chat is written, so another app must add that.
    pub fn has_template(&self) -> bool {
        self.str("tokenizer.chat_template")
            .is_some_and(|t| !t.is_empty())
    }

    pub fn meta(&self) -> ModelMeta {
        let arch = self.str("general.architecture").unwrap_or_default();
        let a = |k: &str| format!("{arch}.{k}");
        let expert_count = self.num(&a("expert_count")).unwrap_or(0);
        let expert_used_count = self.num(&a("expert_used_count")).unwrap_or(0);
        let layers = self.num(&a("block_count")).unwrap_or(0);
        let total: u64 = self.tensors.iter().map(|t| t.1).sum();
        let experts: u64 = self
            .tensors
            .iter()
            .filter(|t| t.0.contains("_exps"))
            .map(|t| t.1)
            .sum();
        let active = if expert_count > 0 && expert_used_count > 0 {
            total - experts + experts / expert_count * expert_used_count
        } else {
            total
        };
        // KV values per token: per-layer KV heads (array in hybrid models, 0 on non-attention layers) x (k + v length).
        let heads = self.num(&a("attention.head_count")).unwrap_or(0);
        let emb = self.num(&a("embedding_length")).unwrap_or(0);
        let head_dim = emb.checked_div(heads).unwrap_or(0);
        let k_len = self.num(&a("attention.key_length")).unwrap_or(head_dim);
        let v_len = self.num(&a("attention.value_length")).unwrap_or(head_dim);
        let kv_heads_sum: u64 = match self.get(&a("attention.head_count_kv")) {
            Some(Value::IntArray(v)) => v.iter().map(|&x| x.max(0) as u64).sum(),
            Some(v) => v.as_u64().unwrap_or(heads) * layers,
            None => heads * layers,
        };
        let template = self.str("tokenizer.chat_template").unwrap_or_default();
        ModelMeta {
            drops_empty_think: [
                r"<think>\n\n</think>\n\n",
                "loop.index0 > ns.last_query_index",
                r"reasoning_content.strip('\n')",
            ]
            .iter()
            .all(|s| template.contains(s)),
            no_tool_format: template.contains("<|start_of_role|>tools")
                && template.contains("<|tool_call|>")
                && !template.contains("tool_calls"),
            moe: expert_count > 0,
            expert_count,
            expert_used_count,
            size_label: self.str("general.size_label"),
            total_params: total,
            active_params: active,
            quant: self
                .num("general.file_type")
                .and_then(ftype_name)
                .map(String::from),
            context_length: self.num(&a("context_length")),
            layers,
            kv_values_per_token: kv_heads_sum * (k_len + v_len),
            thinking: detect_thinking(&template),
            tools: template.contains("tools"),
            license: self.str("general.license"),
            organization: self.str("general.organization"),
            base_model: self.str("general.base_model.0.name"),
            name: self.str("general.name"),
            arch,
        }
    }
}

/// The model type (`general.architecture`) from the first bytes of a GGUF file. It is one of the first keys.
pub fn arch_from_prefix(buf: &[u8]) -> Option<String> {
    let mut r = R(std::io::Cursor::new(buf));
    if &r.bytes::<4>().ok()? != b"GGUF" {
        return None;
    }
    r.u32().ok()?;
    r.u64().ok()?;
    for _ in 0..r.u64().ok()?.min(1_000_000) {
        let key = r.string().ok()?;
        let t = r.u32().ok()?;
        let v = r.value(t).ok()?;
        if key == "general.architecture" {
            return v.as_str().map(String::from);
        }
    }
    None
}

/// MoE or not, from only the first bytes of a GGUF file (a Range download, PLAN 7.6).
/// None = these bytes do not say (cut before the keys, or not GGUF).
pub fn moe_from_prefix(buf: &[u8]) -> Option<bool> {
    let mut r = R(std::io::Cursor::new(buf));
    if &r.bytes::<4>().ok()? != b"GGUF" {
        return None;
    }
    r.u32().ok()?;
    r.u64().ok()?;
    let n_kv = r.u64().ok()?;
    let mut arch: Option<String> = None;
    let mut facts = false;
    for _ in 0..n_kv.min(1_000_000) {
        let key = r.string().ok()?;
        // The word list comes after the model facts and is often longer than the bytes we have.
        if facts && key.starts_with("tokenizer.") {
            return Some(false);
        }
        let t = r.u32().ok()?;
        let v = r.value(t).ok()?;
        if key == "general.architecture" {
            arch = v.as_str().map(String::from);
        } else if arch
            .as_ref()
            .is_some_and(|a| key == format!("{a}.expert_count"))
        {
            return Some(v.as_u64().unwrap_or(0) > 0);
        } else if arch
            .as_ref()
            .is_some_and(|a| key == format!("{a}.block_count"))
        {
            facts = true;
        }
    }
    arch.map(|_| false) // all keys read and no expert count
}

pub fn detect_thinking(template: &str) -> Thinking {
    if template.contains("enable_thinking") {
        Thinking::Toggle
    } else if template.contains("reasoning_effort") {
        Thinking::Effort
    } else if template.contains("<think>") {
        Thinking::AlwaysOn
    } else {
        Thinking::None
    }
}

/// llama.cpp `llama_ftype` numbers.
pub fn ftype_name(t: u64) -> Option<&'static str> {
    Some(match t {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4",
        _ => return None,
    })
}

/// Builds small GGUF files for tests (also used by the gateway tests in the `hey` crate).
pub mod testutil {
    pub enum V<'a> {
        U32(u32),
        Str(&'a str),
        U32Array(&'a [u32]),
        StrArray(&'a [&'a str]),
    }

    pub fn build(kv: &[(&str, V)], tensors: &[(&str, &[u64])]) -> Vec<u8> {
        let mut b = Vec::new();
        let s = |b: &mut Vec<u8>, x: &str| {
            b.extend((x.len() as u64).to_le_bytes());
            b.extend(x.as_bytes());
        };
        b.extend(b"GGUF");
        b.extend(3u32.to_le_bytes());
        b.extend((tensors.len() as u64).to_le_bytes());
        b.extend((kv.len() as u64).to_le_bytes());
        for (k, v) in kv {
            s(&mut b, k);
            match v {
                V::U32(x) => {
                    b.extend(4u32.to_le_bytes());
                    b.extend(x.to_le_bytes());
                }
                V::Str(x) => {
                    b.extend(8u32.to_le_bytes());
                    s(&mut b, x);
                }
                V::U32Array(xs) => {
                    b.extend(9u32.to_le_bytes());
                    b.extend(4u32.to_le_bytes());
                    b.extend((xs.len() as u64).to_le_bytes());
                    xs.iter().for_each(|x| b.extend(x.to_le_bytes()));
                }
                V::StrArray(xs) => {
                    b.extend(9u32.to_le_bytes());
                    b.extend(8u32.to_le_bytes());
                    b.extend((xs.len() as u64).to_le_bytes());
                    xs.iter().for_each(|x| s(&mut b, x));
                }
            }
        }
        for (name, dims) in tensors {
            s(&mut b, name);
            b.extend((dims.len() as u32).to_le_bytes());
            dims.iter().for_each(|d| b.extend(d.to_le_bytes()));
            b.extend(0u32.to_le_bytes());
            b.extend(0u64.to_le_bytes());
        }
        b
    }

    /// A tiny model header. `experts = 0` makes a dense (non-MoE) model.
    pub fn model(arch: &str, experts: u32, template: &str) -> Vec<u8> {
        let k = |s: &str| format!("{arch}.{s}");
        let (ec, eu, cl, bc) = (
            k("expert_count"),
            k("expert_used_count"),
            k("context_length"),
            k("block_count"),
        );
        let mut kv = vec![
            ("general.architecture", V::Str(arch)),
            ("general.file_type", V::U32(15)),
            (cl.as_str(), V::U32(32768)),
            (bc.as_str(), V::U32(2)),
        ];
        if experts > 0 {
            kv.push((ec.as_str(), V::U32(experts)));
            kv.push((eu.as_str(), V::U32(2)));
        }
        // Last, as in real files.
        kv.push(("tokenizer.chat_template", V::Str(template)));
        kv.push(("tokenizer.ggml.tokens", V::StrArray(&["a", "b", "c"])));
        build(
            &kv,
            &[
                ("blk.0.ffn_up_exps.weight", &[4, 4, experts.max(1) as u64]),
                ("token_embd.weight", &[4, 8]),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_moe_header_and_skips_arrays() {
        let g = Gguf::parse(Cursor::new(model(
            "qwen3moe",
            8,
            "{% if enable_thinking %}<think>{% endif %} tools",
        )))
        .unwrap();
        let m = g.meta();
        assert!(m.moe);
        assert_eq!(m.arch, "qwen3moe");
        assert_eq!(m.thinking, Thinking::Toggle);
        assert!(m.tools);
        assert_eq!(m.quant.as_deref(), Some("Q4_K_M"));
        assert_eq!(m.context_length, Some(32768));
        assert_eq!(g.kv["tokenizer.ggml.tokens"], Value::Skipped(3));
        // 4*4*8 expert params, 2 of 8 used -> 32 active + 32 embedding
        assert_eq!(m.total_params, 128 + 32);
        assert_eq!(m.active_params, 32 + 32);
    }

    #[test]
    fn moe_from_the_first_bytes() {
        let moe = model("qwen3moe", 8, "t");
        let dense = model("llama", 0, "t");
        assert_eq!(moe_from_prefix(&moe), Some(true));
        assert_eq!(arch_from_prefix(&moe).as_deref(), Some("qwen3moe"));
        assert_eq!(arch_from_prefix(&moe[..30]), None);
        assert_eq!(moe_from_prefix(&dense), Some(false));
        // Cut after the expert count: still known. Cut in the first key: unknown.
        assert_eq!(moe_from_prefix(&moe[..moe.len() - 100]), Some(true));
        assert_eq!(moe_from_prefix(&moe[..30]), None);
        // Cut inside the word list, before the end of the keys: a real dense model looks like this.
        let words = dense.windows(10).position(|w| w == b"tokenizer.").unwrap();
        assert_eq!(moe_from_prefix(&dense[..words + 30]), Some(false));
        assert_eq!(moe_from_prefix(b"<html>not found</html>"), None);
    }

    #[test]
    fn dense_model_is_not_moe() {
        let m = Gguf::parse(Cursor::new(model("llama", 0, "plain")))
            .unwrap()
            .meta();
        assert!(!m.moe);
        assert_eq!(m.thinking, Thinking::None);
        assert!(!m.tools);
    }

    #[test]
    fn hybrid_kv_heads_array_sums_attention_layers() {
        let b = build(
            &[
                ("general.architecture", V::Str("h")),
                ("h.block_count", V::U32(4)),
                ("h.attention.head_count", V::U32(8)),
                ("h.embedding_length", V::U32(64)),
                ("h.attention.head_count_kv", V::U32Array(&[0, 2, 0, 2])),
            ],
            &[],
        );
        // 4 KV heads in total x (8 + 8) head dims
        assert_eq!(
            Gguf::parse(Cursor::new(b))
                .unwrap()
                .meta()
                .kv_values_per_token,
            4 * 16
        );
    }

    #[test]
    fn corrupt_and_truncated_files_error_without_panic() {
        assert!(Gguf::parse(Cursor::new(b"NOPE".to_vec())).is_err());
        assert!(Gguf::parse(Cursor::new(Vec::new())).is_err());
        let full = model("qwen3moe", 8, "x");
        for cut in [5, 12, 24, 40, full.len() / 2, full.len() - 3] {
            assert!(
                Gguf::parse(Cursor::new(full[..cut].to_vec())).is_err(),
                "cut at {cut}"
            );
        }
        let mut huge = full.clone();
        huge[16..24].copy_from_slice(&u64::MAX.to_le_bytes()); // kv count
        assert!(Gguf::parse(Cursor::new(huge)).is_err());
    }

    #[test]
    fn thinking_detection() {
        assert_eq!(detect_thinking("{{ reasoning_effort }}"), Thinking::Effort);
        assert_eq!(detect_thinking("<think>"), Thinking::AlwaysOn);
    }
}
