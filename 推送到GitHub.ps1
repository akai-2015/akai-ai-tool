# 推送到 GitHub（走 Git Data API，一次提交，不受本机 github.com 443 被墙影响）
# 用法：
#   .\推送到GitHub.ps1                       # 自动从「Windows 凭据管理器 / git credential」取 Token
#   .\推送到GitHub.ps1 -Token ghp_xxx -Message "v1.1.0"
param(
  [string]$Token = "",
  [string]$Owner = "akai-2015",
  [string]$Repo  = "akai-ai-tool",
  [string]$Branch = "main",
  [string]$Message = ""
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

if (-not $Token) { $Token = $env:GITHUB_TOKEN }
if (-not $Token) { throw "没有可用的 GitHub Token。请到 https://github.com/settings/tokens 生成（勾 repo），用 -Token 传入或设到 `$env:GITHUB_TOKEN。" }

if (-not $Message) {
  $Message = "$(git rev-parse --short HEAD) 同步源码（$((git ls-files | Measure-Object).Count) 个文件）"
}

$base = "https://api.github.com/repos/$Owner/$Repo"
$headers = @{
  Authorization = "token $Token"
  "User-Agent"  = "akai-ai-tool-publisher"
  Accept        = "application/vnd.github+json"
}

# 1. 校验 Token
$me = Invoke-RestMethod -Uri "https://api.github.com/user" -Headers $headers -TimeoutSec 30
"Token 有效：$($me.login)"

# 2. 逐个文件建 blob
$files = git -c core.quotepath=false ls-files
"待推送文件：$($files.Count) 个"
$entries = @()
$i = 0
foreach ($f in $files) {
  $i++
  $full = Join-Path $root ($f -replace '/', '\')
  if (-not (Test-Path -LiteralPath $full)) { "  跳过（本地不存在）：$f"; continue }
  $b64 = [Convert]::ToBase64String([IO.File]::ReadAllBytes($full))
  $body = @{ content = $b64; encoding = "base64" } | ConvertTo-Json -Compress
  $blob = Invoke-RestMethod -Uri "$base/git/blobs" -Headers $headers -Method Post -Body $body -ContentType "application/json" -TimeoutSec 60
  $entries += @{ path = $f; mode = "100644"; type = "blob"; sha = $blob.sha }
  Write-Progress -Activity "上传文件" -Status "$i/$($files.Count)  $f" -PercentComplete ($i * 100 / $files.Count)
}
Write-Progress -Activity "上传文件" -Completed
"blob 建好：$($entries.Count) 个"

# 3. 建 tree
$treeBody = @{ tree = $entries } | ConvertTo-Json -Depth 6 -Compress
$tree = Invoke-RestMethod -Uri "$base/git/trees" -Headers $headers -Method Post -Body $treeBody -ContentType "application/json" -TimeoutSec 60
"tree：$($tree.sha)"

# 4. 建 commit（父提交取当前分支 HEAD）
$parents = @()
try {
  $ref = Invoke-RestMethod -Uri "$base/git/ref/heads/$Branch" -Headers $headers -TimeoutSec 30
  $parents = @($ref.object.sha)
} catch { "分支 $Branch 尚无提交，作为首个提交推送。" }

$commitBody = @{ message = $Message; tree = $tree.sha; parents = $parents } | ConvertTo-Json -Compress
$commit = Invoke-RestMethod -Uri "$base/git/commits" -Headers $headers -Method Post -Body $commitBody -ContentType "application/json" -TimeoutSec 60
"commit：$($commit.sha)"

# 5. 移动分支
if ($parents.Count -eq 0) {
  $refBody = @{ ref = "refs/heads/$Branch"; sha = $commit.sha } | ConvertTo-Json -Compress
  Invoke-RestMethod -Uri "$base/git/refs" -Headers $headers -Method Post -Body $refBody -ContentType "application/json" -TimeoutSec 30 | Out-Null
} else {
  $refBody = @{ sha = $commit.sha; force = $false } | ConvertTo-Json -Compress
  Invoke-RestMethod -Uri "$base/git/refs/heads/$Branch" -Headers $headers -Method Patch -Body $refBody -ContentType "application/json" -TimeoutSec 30 | Out-Null
}

"完成：https://github.com/$Owner/$Repo/tree/$Branch"
