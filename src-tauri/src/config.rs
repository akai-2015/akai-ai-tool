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
}

impl Default for ModelOverride {
    fn default() -> Self {
        Self { alias: String::new(), ctx: 0, gpu_layers: 0, extra: String::new() }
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
            default_ctx: 8192,
            default_parallel: 2,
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
            overrides: HashMap::new(),
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        data_dir().join("settings.json")
    }
    pub fn load() -> Self {
        match std::fs::read_to_string(Self::path()) {
            Ok(t) => serde_json::from_str(&t).unwrap_or_default(),
            Err(_) => Self::default(),
        }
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
}
