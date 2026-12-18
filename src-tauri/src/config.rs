use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
pub struct ModelOverride {
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub ctx: u32,
    #[serde(default)]
    pub gpu_layers: i32,
    #[serde(default)]
    pub extra: String,
    /// 加载方式：空=自动，none=不加 mmap（整块读进内存），mmap=保留内存映射
    #[serde(default)]
    pub load_mode: String,
    /// Flash Attention：空=自动，on=强制开，off=强制关
    #[serde(default)]
    pub flash_attn: String,
    /// KV 缓存类型：空=模型默认（一般 F16），q8_0 / q4_0 省显存
    #[serde(default)]
    pub kv_type: String,
    /// 思考模式：空=默认，off=关，low/mid/high=思考预算 1K/4K/不限
    #[serde(default)]
    pub think: String,
}

impl Default for ModelOverride {
    fn default() -> Self {
        Self {
            alias: String::new(),
            ctx: 0,
            gpu_layers: 0,
            extra: String::new(),
            load_mode: String::new(),
            flash_attn: String::new(),
            kv_type: String::new(),
            think: String::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// llama-server.exe 路径，空则自动发现
    pub llama_server_path: String,
    /// 模型服务目录：router 递归扫描这个目录下的 gguf，一个端口挂全部模型
    pub models_dir: String,
    /// 仅用于「模型库」浏览的额外目录
    pub gguf_dirs: Vec<String>,
    pub ollama_url: String,
    /// 对外唯一端口（OpenAI 兼容入口）
    pub service_port: u16,
    /// 内部 router 端口，不对外暴露
    pub router_port: u16,
    /// 同时驻留显存的模型上限（超出按 LRU 卸载）
    pub max_loaded: u32,
    pub default_ctx: u32,
    pub default_parallel: u32,
    pub default_threads: u32,
    pub gpu_layers: i32,
    pub auto_start_service: bool,
    pub auto_start_ollama: bool,
    /// 首次加载的模型（可空）
    pub preload_model: String,
    pub hf_endpoint: String,
    pub model_dir: String,
    /// light | dark
    pub theme: String,
    /// 软件更新检查源（JSON: {"version":"0.3.0","url":"...","notes":"..."}），空则不检查
    pub update_feed: String,
    /// 客户端升级源：GitHub 仓库 owner/repo（读 Releases 的 latest），填了优先于 update_feed
    pub update_repo: String,
    /// 对外端口是否允许局域网访问（绑 0.0.0.0 而不是 127.0.0.1）
    pub allow_lan: bool,
    /// 只允许加载这些模型（写 id 或 gguf 完整路径）；空 = 不限制。
    /// 只想常驻一个大模型时用它：白名单外的模型既不自动加载，调用也会被拒绝。
    pub only_load: Vec<String>,
    /// 预设加载：应用启动/重启服务后自动驻留这些模型（不影响其他模型能否按需加载）
    pub preload_models: Vec<String>,
    /// 对外接口的 API 密钥；空 = 不校验（谁都能调）
    pub api_key: String,
    /// 本机（127.0.0.1 / ::1）调用是否免密钥
    pub api_key_local_free: bool,
    /// 每个模型的参数覆盖
    pub overrides: HashMap<String, ModelOverride>,
}

pub fn data_dir() -> PathBuf {
    let d = dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ModelDeck");
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::create_dir_all(d.join("logs"));
    d
}

pub fn logs_dir() -> PathBuf {
    let d = data_dir().join("logs");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl Default for Settings {
    fn default() -> Self {
        let mut gguf_dirs = Vec::new();
        for p in ["D:\\AI-Models", "D:\\models", "D:\\AI", "E:\\models"] {
            if std::path::Path::new(p).is_dir() {
                gguf_dirs.push(p.to_string());
            }
        }
        if let Some(home) = dirs::home_dir() {
            let m = home.join("Models");
            if m.is_dir() {
                gguf_dirs.push(m.to_string_lossy().to_string());
            }
        }
        let model_dir = if std::path::Path::new("D:\\AI-Models").is_dir() {
            "D:\\AI-Models".to_string()
        } else {
            data_dir().join("models").to_string_lossy().to_string()
        };
        Settings {
            llama_server_path: String::new(),
            models_dir: model_dir.clone(),
            gguf_dirs,
            ollama_url: "http://127.0.0.1:11434".into(),
            service_port: 18080,
            router_port: 18200,
            max_loaded: 3,
            // 单会话就要拿满 16K：并发 1 + 上下文 16384。
            // 老默认是「8K × 并发 2」，每槽只剩 8K，长提示词（全方位分析 8~11k）会被服务端拒绝
            default_ctx: 16384,
            default_parallel: 1,
            default_threads: 8,
            gpu_layers: 999,
            auto_start_service: true,
            auto_start_ollama: true,
            preload_model: String::new(),
            hf_endpoint: "https://hf-mirror.com".into(),
            model_dir,
            theme: "light".into(),
            update_feed: String::new(),
            update_repo: "akai-2015/akai-ai-tool".into(),
            allow_lan: false,
            only_load: Vec::new(),
            preload_models: Vec::new(),
            api_key: String::new(),
            api_key_local_free: true,
            overrides: HashMap::new(),
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        data_dir().join("settings.json")
    }    pub fn load() -> Self {
        let mut s = match std::fs::read_to_string(Self::path()) {
            Ok(t) => serde_json::from_str(&t).unwrap_or_default(),
            Err(_) => Self::default(),
        };
        // 老版本的默认值是「8K × 并发 2」，两个槽平分后每个会话只剩 8K
        // （更早还是 4K），长提示词一律被拒。这里把原封不动的老默认值
        // 迁到「16K × 并发 1」，让单个会话能用满 16384，用户自己改过的值不动。
        if s.default_parallel == 2 && s.default_ctx == 8192 {
            s.default_parallel = 1;
            s.default_ctx = 16384;
            let _ = s.save();
            crate::oplog::log(
                "设置",
                "上下文默认值迁移：8K×并发2 → 16K×并发1（单会话可用满 16384，避免长提示词被截断）",
            );
        }
        s
    }
    pub fn save(&self) -> Result<(), String> {
        let t = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::path(), t).map_err(|e| e.to_string())
    }
    /// 某模型生效的 ctx / ngl（覆盖优先）
    pub fn ctx_for(&self, id: &str) -> u32 {
        match self.overrides.get(id) {
            Some(o) if o.ctx > 0 => o.ctx,
            _ => self.default_ctx,
        }
    }
    pub fn ngl_for(&self, id: &str) -> i32 {
        match self.overrides.get(id) {
            Some(o) if o.gpu_layers != 0 => o.gpu_layers,
            _ => self.gpu_layers,
        }
    }
    pub fn alias_for(&self, id: &str) -> String {
        self.overrides
            .get(id)
            .map(|o| o.alias.trim().to_string())
            .unwrap_or_default()
    }
    /// 这个模型允不允许加载：白名单为空 = 全放行，否则只认名单里的 id / 路径（按文件名也算命中）
    pub fn allows(&self, id: &str, path: &str) -> bool {
        if self.only_load.is_empty() {
            return true;
        }
        let base = |s: &str| -> String {
            s.rsplit(['\\', '/'])
                .next()
                .unwrap_or(s)
                .trim_end_matches(".gguf")
                .to_lowercase()
        };
        let want = base(path);
        self.only_load.iter().any(|w| {
            let w = w.trim();
            !w.is_empty()
                && (w.eq_ignore_ascii_case(id) || w.eq_ignore_ascii_case(path) || base(w) == want)
        })
    }
}

#[cfg(test)]
mod only_load_tests {
    use super::*;

    fn s(only: Vec<&str>) -> Settings {
        Settings {
            only_load: only.into_iter().map(|x| x.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn empty_whitelist_allows_everything() {
        let st = s(vec![]);
        assert!(st.allows("Qwen3-4B", "D:\\AI-Models\\a\\Qwen3-4B.gguf"));
    }

    #[test]
    fn whitelist_matches_path_and_basename() {
        let st = s(vec!["D:\\AI-Models\\a\\Qwen3-4B-Q4_K_M.gguf"]);
        assert!(st.allows("Qwen3-4B-Q4_K_M", "D:\\AI-Models\\a\\Qwen3-4B-Q4_K_M.gguf"));
        // 大小写 / 反斜杠差异也算命中
        assert!(st.allows(
            "Qwen3-4B-Q4_K_M",
            "d:/ai-models/a/qwen3-4b-q4_k_m.gguf"
        ));
    }

    #[test]
    fn other_models_are_rejected() {
        let st = s(vec!["Qwen3-4B-Q4_K_M.gguf"]);
        assert!(!st.allows("gemma-4-12b", "D:\\AI-Models\\b\\gemma-4-12b-IQ4_XS.gguf"));
    }
}
