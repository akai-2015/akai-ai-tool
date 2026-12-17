use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Serialize)]
pub struct ModelFile {
    pub path: String,
    pub name: String,
    pub file_name: String,
    pub size_mb: u64,
    pub quant: String,
    pub kind: String,
    pub dir: String,
    pub mmproj: Option<String>,
}

/// 常见量化档位，按精度从高到低排列
const QUANTS: &[&str] = &[
    "BF16", "F16", "Q8_0", "Q8_K_XL", "Q6_K_XL", "Q6_K", "Q5_K_XL", "Q5_K_M", "Q5_K_S", "Q5_0",
    "Q4_K_XL", "Q4_K_M", "Q4_K_S", "Q4_1", "Q4_0", "IQ4_XS", "IQ4_NL", "Q3_K_XL", "Q3_K_L",
    "Q3_K_M", "Q3_K_S", "IQ3_XS", "IQ3_M", "IQ3_XXS", "Q2_K_XL", "Q2_K", "IQ2_XS", "IQ2_XXS",
    "IQ1_S", "IQ1_M",
];

/// 识别模型用途（文本 / 多模态·视觉 / 语音 / 图像生成 / 视频生成 / 文本嵌入 / 重排）
pub fn kind_of(name: &str, path: &str, has_mmproj: bool) -> String {
    let h = format!("{} {}", name, path).to_lowercase();
    let has = |k: &str| h.contains(k);
    // 先判「不能单独加载」的两类：草稿（投机解码）与视觉投影，否则会被同目录的
    // mmproj 连带判成多模态，看起来像能直接用
    if has("dspark") || has("dflash") || has("draft") || has("eagle-") || has("mtp-") || has("-mtp") {
        return "草稿模型".into();
    }
    if has("mmproj") || has("projector") {
        return "视觉投影".into();
    }
    if has("rerank") || has("bge-reranker") {
        return "重排".into();
    }
    if has("embed") || has("/bge") || has("bge-") || has("gte-") || has("text2vec") || has("m3e") {
        return "文本嵌入".into();
    }
    if has("whisper") || has("asr") || has("tts") || has("audio") || has("speech") || has("voice")
        || has("parakeet") || has("kokoro") || has("cosyvoice") || has("sovits") || has("vieneu")
    {
        return "语音".into();
    }
    if has_mmproj || has("mmproj") || has("vision") || has("-vl") || has("vl-") || has("vl_")
        || has("qwen3vl") || has("qwen2.5vl") || has("qwen2vl") || has("llava")
        || has("multimodal") || has("minicpm-v") || has("omni") || has("visual")
        || has("ocr")
    {
        return "多模态·视觉".into();
    }
    if has("i2v") || has("t2v") || has("wan2") || has("wanx") || has("hunyuanvideo") || has("ltx-video")
        || has("lipsync") || has("svd_") || has("cosmos") || has("ref2va") || has("fl2va")
        || has("i2va") || has("minimax_h3") || has("hyperflow")
    {
        return "视频生成".into();
    }
    if has("flux") || has("sdxl") || has("sd3") || has("stable-diffusion") || has("qwen-image")
        || has("kolors") || has("pixart") || has("qwen_image") || has("z_image") || has("z-image")
        || has("zimage")
    {
        return "图像生成".into();
    }
    "文本".into()
}

pub fn quant_from_name(name: &str) -> String {
    let up = name.to_uppercase();
    for q in QUANTS {
        if up.contains(q) {
            return (*q).to_string();
        }
    }
    if up.contains("FP16") {
        return "F16".into();
    }
    "未知".into()
}

/// 每 GB 权重在大致 Q4 水平下所需显存系数（含 KV cache 粗估）
pub fn estimate_vram_mb(size_mb: u64, ctx: u32) -> u64 {
    let weights = (size_mb as f64 * 1.08) as u64;
    let kv = (ctx as f64 / 1024.0 * 90.0) as u64; // 8k 上下文约 0.7GB
    weights + kv + 600
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if n == "logs" || n == "tmp" || n.starts_with('.') {
                continue;
            }
            walk(&p, depth - 1, out);
        } else if p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("gguf"))
            == Some(true)
        {
            out.push(p);
        }
    }
}

fn token_set(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(|t| t.to_string())
        .collect()
}

/// mmproj 与主模型名字的公共词数（用来判断这个投影文件到底属于谁）
fn mm_common(model: &str, mmproj: &str) -> usize {
    let a = token_set(model);
    let b = token_set(mmproj);
    a.iter().filter(|t| b.contains(t)).count()
}

pub fn scan_models(dirs: &[String]) -> Vec<ModelFile> {
    let mut files = Vec::new();
    for d in dirs {
        let p = PathBuf::from(d);
        if p.is_dir() {
            walk(&p, 3, &mut files);
        }
    }
    let mut out: Vec<ModelFile> = Vec::new();
    let mmprojs: Vec<&PathBuf> = files
        .iter()
        .filter(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase().starts_with("mmproj"))
                .unwrap_or(false)
        })
        .collect();

    // 同一个目录里可能放着好几个模型，投影文件不能整目录共用，
    // 否则会出现「纯文本模型也标成多模态」。先按名字配对，再按数量补齐。
    let mut mm_by_dir: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for p in &mmprojs {
        let k = p.parent().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        mm_by_dir.entry(k).or_default().push(p.to_string_lossy().to_string());
    }
    let mut mains_by_dir: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for f in &files {
        let fnm = f.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
        if fnm.starts_with("mmproj") || !fnm.ends_with(".gguf") {
            continue;
        }
        let k = f.parent().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        mains_by_dir
            .entry(k)
            .or_default()
            .push(f.to_string_lossy().to_lowercase());
    }
    let mut pair: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (dir, mms) in &mm_by_dir {
        let Some(mains) = mains_by_dir.get(dir) else { continue };
        let mut scored: Vec<(usize, String, String)> = Vec::new();
        for mm in mms {
            for m in mains {
                let c = mm_common(m, mm);
                if c >= 2 {
                    scored.push((c, m.clone(), mm.clone()));
                }
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        let mut taken_m: Vec<String> = Vec::new();
        let mut taken_mm: Vec<String> = Vec::new();
        for (_, m, mm) in scored {
            if taken_m.contains(&m) || taken_mm.contains(&mm) {
                continue;
            }
            pair.insert(m.clone(), mm.clone());
            taken_m.push(m);
            taken_mm.push(mm);
        }
        // 目录里主模型和投影文件一样多时，剩下的按顺序一对一补上（mmproj-BF16 这种通用命名）
        if mms.len() == mains.len() {
            let rest_mm: Vec<&String> = mms.iter().filter(|x| !taken_mm.contains(*x)).collect();
            let rest_m: Vec<&String> = mains.iter().filter(|x| !taken_m.contains(*x)).collect();
            for (m, mm) in rest_m.iter().zip(rest_mm.iter()) {
                pair.insert((*m).clone(), (*mm).clone());
            }
        }
    }

    for f in &files {
        let file_name = f.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        if file_name.to_lowercase().starts_with("mmproj") {
            continue;
        }
        let size_mb = std::fs::metadata(f).map(|m| m.len() / 1024 / 1024).unwrap_or(0);
        let mmproj = pair.get(&f.to_string_lossy().to_lowercase()).cloned();
        out.push(ModelFile {
            path: f.to_string_lossy().to_string(),
            name: file_name.trim_end_matches(".gguf").to_string(),
            quant: quant_from_name(&file_name),
            kind: kind_of(&file_name, &f.to_string_lossy(), mmproj.is_some()),
            file_name,
            size_mb,
            dir: f.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            mmproj,
        });
    }
    out.sort_by(|a, b| b.size_mb.cmp(&a.size_mb));
    out
}

pub fn peek_one(path: &str) -> Result<ModelFile, String> {
    let f = PathBuf::from(path);
    if !f.is_file() {
        return Err(format!("不是文件：{path}"));
    }
    let file_name = f.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let size_mb = std::fs::metadata(&f).map(|m| m.len() / 1024 / 1024).unwrap_or(0);
    let dir = f.parent().map(|p| p.to_path_buf());
    let mut mmproj: Option<String> = None;
    if let Some(d) = &dir {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.starts_with("mmproj") && n.ends_with(".gguf") {
                    mmproj = Some(e.path().to_string_lossy().to_string());
                    break;
                }
            }
        }
    }
    Ok(ModelFile {
        path: f.to_string_lossy().to_string(),
        name: file_name.trim_end_matches(".gguf").to_string(),
        quant: quant_from_name(&file_name),
        kind: kind_of(&file_name, &f.to_string_lossy(), mmproj.is_some()),
        file_name,
        size_mb,
        dir: dir.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        mmproj,
    })
}

pub fn find_llama_server(pref: &str, dirs: &[String]) -> Option<PathBuf> {
    if !pref.trim().is_empty() && Path::new(pref).is_file() {
        return Some(PathBuf::from(pref));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    for d in dirs {
        let root = PathBuf::from(d);
        if !root.is_dir() {
            continue;
        }
        let mut found = Vec::new();
        let _ = walk_exe(&root, 3, &mut found);
        candidates.extend(found);
    }
    for p in [
        "D:\\AI-Models\\llama.cpp\\llama-server.exe",
        "C:\\llama.cpp\\llama-server.exe",
    ] {
        if Path::new(p).is_file() {
            candidates.push(PathBuf::from(p));
        }
    }
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let c = dir.join("llama-server.exe");
            if c.is_file() {
                candidates.push(c);
            }
        }
    }
    // 优先选择带 CUDA 加速的构建
    candidates.sort_by_key(|p| {
        let s = p.to_string_lossy().to_lowercase();
        if s.contains("cuda") {
            0
        } else if s.contains("vulkan") {
            1
        } else {
            2
        }
    });
    candidates.into_iter().next()
}

fn walk_exe(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Option<()> {
    if depth == 0 {
        return None;
    }
    let rd = std::fs::read_dir(dir).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            let _ = walk_exe(&p, depth - 1, out);
        } else if p
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("llama-server.exe"))
            == Some(true)
        {
            out.push(p);
        }
    }
    Some(())
}

pub fn ollama_exe() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        cands.push(local.join("Programs").join("Ollama").join("ollama.exe"));
        cands.push(local.join("Programs").join("Ollama").join("ollama app.exe"));
    }
    for p in [
        "C:\\Program Files\\Ollama\\ollama.exe",
        "C:\\Program Files\\Ollama\\ollama app.exe",
    ] {
        cands.push(PathBuf::from(p));
    }
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            cands.push(dir.join("ollama.exe"));
        }
    }
    cands.into_iter().find(|p| p.is_file())
}
