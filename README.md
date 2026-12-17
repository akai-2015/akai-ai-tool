# 阿凯AI工具

本地大模型一键挂载台：一个端口挂全部本地模型，兼容 OpenAI 接口。基于 **Tauri 2 + React 18 + llama.cpp**，绿色安装包，数据全部留在本机。

## 功能

- **单端口多模型**：内置 router，一个端口（默认 `127.0.0.1:11500`）按模型名分发到各自的 llama.cpp 实例
- **一键下载/切换 llama.cpp**：自动识别 CPU 指令集（AVX2 / AVX512 / CUDA），切换构建版本
- **模型库管理**：导入本地 GGUF、按需加载、常驻内存、实时内存与生成速度监控
- **客户端自动更新**：从 GitHub Releases 检查新版本、下载安装包并静默升级（本仓库即升级源）
- **服务与日志**：对外网关开关、请求日志抽屉、异常追踪

## 技术栈

| 层 | 选型 |
| --- | --- |
| 壳 | Tauri 2（NSIS 安装包，Windows x64） |
| 前端 | React 18 + TypeScript + Vite |
| 后端 | Rust（tokio / reqwest / serde） |
| 推理 | llama.cpp（`llama-server` 多实例 + 自研 router） |

## 开发

```powershell
npm install
npm run tauri dev
```

## 构建安装包

```powershell
npm run tauri build
# 产物：src-tauri\target\release\bundle\nsis\阿凯AI工具_<版本>_x64-setup.exe
```

## 客户端更新怎么用

1. 打开 **设置 → 高级 → 客户端更新**
2. 仓库填 `akai-2015/akai-ai-tool`（新版本默认已填）
3. 点「检查更新」→ 有新版本时点「下载并安装」

更新源就是本仓库的 Releases。发布新版本时：

- Tag 用 `v<版本号>`，例如 `v1.1.0`
- 附件放 NSIS 安装包；GitHub 上传接口会把中文文件名截断，`发布新版本.ps1` 会自动规范成 `akai-ai-tool_<版本>_x64-setup.exe`
- 客户端按「`setup` + `x64` + `.exe`」挑选附件，找不到时依次退到 `.msi` 或唯一 `.exe`

本机下载走直连 + `gh-proxy.com` + `ghfast.top` 镜像兜底（国内 `github.com:443` 常被墙，实测 `gh-proxy.com` 可用）；检查版本走 `https://api.github.com/repos/<仓库>/releases/latest`。

## 数据目录

`%APPDATA%\ModelDeck`：`settings.json`、`logs\update.log`、`llama\<build>\`、`updates\`（升级包下载到这里）

## 发布脚本

仓库自带两个脚本（需要 GitHub Token，个人访问令牌勾 `repo` 权限）：

```powershell
# 1) 把本地源码推上去（走 Git Data API，一次提交）
.\推送到GitHub.ps1 -Token ghp_xxx -Message "v1.1.0"

# 2) 发布版本并上传安装包
.\发布新版本.ps1 -Token ghp_xxx -Version 1.1.0 -AssetPath "src-tauri\target\release\bundle\nsis\阿凯AI工具_1.1.0_x64-setup.exe"
```

## 许可

内部项目，未开源授权，保留所有权利。
