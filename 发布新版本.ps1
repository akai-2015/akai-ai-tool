# 发布新版本到 GitHub Releases（客户端更新源）
# 用法：
#   .\发布新版本.ps1 -Version 1.1.0 -AssetPath "src-tauri\target\release\bundle\nsis\阿凯AI工具_1.1.0_x64-setup.exe"
#   .\发布新版本.ps1 -Version 1.1.0 -AssetPath ... -Token ghp_xxx -Notes "更新说明"
param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$AssetPath,
  [string]$Token = "",
  [string]$Owner = "akai-2015",
  [string]$Repo  = "akai-ai-tool",
  [string]$Notes = "",
  [switch]$Draft
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

if (-not $Token) { $Token = $env:GITHUB_TOKEN }
if (-not $Token) { throw "没有可用的 GitHub Token。请用 -Token 传入或设到 `$env:GITHUB_TOKEN。" }
if (-not (Test-Path -LiteralPath $AssetPath)) { throw "安装包不存在：$AssetPath" }

$asset = Get-Item -LiteralPath $AssetPath
$tag = if ($Version -like "v*") { $Version } else { "v$Version" }
$ver = $tag.TrimStart("v")
$repo = "$Owner/$Repo"
$headers = @{
  Authorization = "token $Token"
  "User-Agent"  = "akai-ai-tool-publisher"
  Accept        = "application/vnd.github+json"
}
if (-not $Notes) {
  $Notes = @"
阿凯AI工具 v$ver

- 新增「客户端更新」：设置 → 高级 → 客户端更新，可从本仓库检查新版本、下载并静默升级
- 更新源默认已填 $repo，无需手填
- 修复安装包识别只认旧前缀的问题
"@
}

# 1. 建或复用 Release
$createBody = @{
  tag_name         = $tag
  target_commitish = "main"
  name             = "阿凯AI工具 $tag"
  body             = $Notes
  draft            = [bool]$Draft
  prerelease       = $false
} | ConvertTo-Json -Compress

$release = $null
try {
  $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases" -Headers $headers -Method Post -Body $createBody -ContentType "application/json" -TimeoutSec 60
  "Release 已创建：$($release.html_url)"
} catch {
  if ($_.Exception.Response.StatusCode.value__ -eq 422) {
    "该 tag 的 Release 已存在，改为复用。"
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/tags/$tag" -Headers $headers -TimeoutSec 30
  } else { throw }
}

# 2. 定附件名（GitHub 上传接口会把中文名截掉，统一改成纯 ASCII）
$assetName = $asset.Name
if ($assetName -match '[^\x00-\x7F]') {
  $ext = [IO.Path]::GetExtension($assetName)          # .exe / .msi
  $kind = if ($assetName -match 'msi') { "x64.msi" } else { "x64-setup.exe" }
  $assetName = "$($Repo.Split('/')[-1])`_$ver`_$kind"
  "附件名含中文，按 ASCII 规范化为：$assetName"
}

# 同名附件先删再传
foreach ($a in @($release.assets)) {
  if ($a -and $a.name -eq $assetName) {
    "删除同名旧附件：$($a.name)"
    Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/assets/$($a.id)" -Headers $headers -Method Delete -TimeoutSec 30 | Out-Null
  }
}

"上传 $($asset.Name) -> $assetName（$([math]::Round($asset.Length/1MB,2)) MB）..."
$uploadUrl = "https://uploads.github.com/repos/$repo/releases/$($release.id)/assets?name=$assetName"
Add-Type -AssemblyName System.Net.Http
$client = [System.Net.Http.HttpClient]::new()
$client.Timeout = [TimeSpan]::FromMinutes(15)
$client.DefaultRequestHeaders.Add("Authorization", "token $Token")
$client.DefaultRequestHeaders.Add("User-Agent", "akai-ai-tool-publisher")
$client.DefaultRequestHeaders.Add("Accept", "application/vnd.github+json")
$body = [System.Net.Http.ByteArrayContent]::new([IO.File]::ReadAllBytes($asset.FullName))
$body.Headers.ContentType = [System.Net.Http.Headers.MediaTypeHeaderValue]::new("application/octet-stream")
$resp = $client.PostAsync($uploadUrl, $body).GetAwaiter().GetResult()
$text = $resp.Content.ReadAsStringAsync().GetAwaiter().GetResult()
if (-not $resp.IsSuccessStatusCode) { throw "上传失败（$([int]$resp.StatusCode)）：$text" }
$up = $text | ConvertFrom-Json
"上传完成：$($up.name)  $([math]::Round($up.size/1MB,2)) MB"
"下载地址（客户端会自动挑这个包）：$($up.browser_download_url)"
"Release 页面：$($release.html_url)"
