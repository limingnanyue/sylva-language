[CmdletBinding()]
param(
    [string]$Cargo = $(if ($env:CARGO) { $env:CARGO } else { 'cargo' }),
    [string]$Rustc = $(if ($env:RUSTC) { $env:RUSTC } else { 'rustc' }),
    [switch]$SkipBuild,
    [switch]$SkipSmokeTest
)

$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$cargoToml = Join-Path $repoRoot 'Cargo.toml'
$versionMatch = Select-String -LiteralPath $cargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionMatch) { throw '无法从 Cargo.toml 读取版本号' }
$version = $versionMatch.Matches[0].Groups[1].Value
$packageName = "sylva-$version-windows-x64"
$distRoot = [IO.Path]::GetFullPath((Join-Path $repoRoot 'dist'))
$stage = [IO.Path]::GetFullPath((Join-Path $distRoot $packageName))
$zip = Join-Path $distRoot "$packageName.zip"
$zipHashFile = "$zip.sha256"
$separator = [IO.Path]::DirectorySeparatorChar

if (-not $stage.StartsWith($distRoot + $separator, [StringComparison]::OrdinalIgnoreCase)) {
    throw "暂存目录不在 dist 内：$stage"
}
if (-not ([IO.Path]::GetFullPath($zip)).StartsWith($distRoot + $separator, [StringComparison]::OrdinalIgnoreCase)) {
    throw "压缩包路径不在 dist 内：$zip"
}

if (-not $SkipBuild) {
    Push-Location $repoRoot
    try {
        & $Cargo build --release --manifest-path $cargoToml
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release 失败，退出码 $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

$builtCompiler = Join-Path $repoRoot 'target\release\sylva.exe'
if (-not (Test-Path -LiteralPath $builtCompiler -PathType Leaf)) {
    throw "找不到编译器产物：$builtCompiler"
}

$rustcCommand = Get-Command $Rustc -ErrorAction Stop
$rustcPath = $rustcCommand.Source
$sysroot = (& $rustcPath --print sysroot).Trim()
if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $sysroot -PathType Container)) {
    throw "无法取得 Rust sysroot：$sysroot"
}
$verboseLines = @(& $rustcPath --version --verbose)
if ($LASTEXITCODE -ne 0) { throw '无法读取 rustc 版本信息' }
$hostLine = $verboseLines | Where-Object { $_ -like 'host: *' } | Select-Object -First 1
if (-not $hostLine) { throw '无法从 rustc -vV 读取 host 目标' }
$hostTriple = $hostLine.Substring(6).Trim()
if ($hostTriple -ne 'x86_64-pc-windows-msvc') {
    throw "Windows 发布包需要 x86_64-pc-windows-msvc 工具链，当前为 $hostTriple"
}

if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
if (Test-Path -LiteralPath $zipHashFile) { Remove-Item -LiteralPath $zipHashFile -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

function Copy-OneMatch {
    param([string]$SourceDirectory, [string]$Pattern, [string]$Destination, [string]$Label)
    $found = @(Get-ChildItem -LiteralPath $SourceDirectory -Filter $Pattern -File | Sort-Object Name)
    if ($found.Count -ne 1) {
        throw "$Label 需要恰好一个文件，实际匹配 $($found.Count) 个：$Pattern"
    }
    Copy-Item -LiteralPath $found[0].FullName -Destination $Destination
}

$rootDocs = @(
    'README.md',
    'CHANGELOG.md',
    'LICENSE',
    'NOTICE',
    'THIRD_PARTY_NOTICES.md',
    'CONTRIBUTING.md',
    'ROADMAP.md',
    'SECURITY.md',
    'CODE_OF_CONDUCT.md'
)
foreach ($doc in $rootDocs) {
    $source = Join-Path $repoRoot $doc
    if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "缺少发布文件：$source" }
    Copy-Item -LiteralPath $source -Destination (Join-Path $stage $doc)
}
Copy-Item -LiteralPath (Join-Path $repoRoot 'docs') -Destination (Join-Path $stage 'docs') -Recurse
Copy-Item -LiteralPath (Join-Path $repoRoot 'examples') -Destination (Join-Path $stage 'examples') -Recurse
Copy-Item -LiteralPath $builtCompiler -Destination (Join-Path $stage 'sylva.exe')

$toolsBin = Join-Path $stage 'tools\bin'
New-Item -ItemType Directory -Force -Path $toolsBin | Out-Null
Copy-Item -LiteralPath (Join-Path $sysroot 'bin\rustc.exe') -Destination (Join-Path $toolsBin 'rustc.exe')
Copy-OneMatch (Join-Path $sysroot 'bin') 'rustc_driver-*.dll' $toolsBin 'rustc_driver'
$rustLld = Join-Path $sysroot "lib\rustlib\$hostTriple\bin\rust-lld.exe"
if (-not (Test-Path -LiteralPath $rustLld -PathType Leaf)) { throw "找不到 rust-lld：$rustLld" }
Copy-Item -LiteralPath $rustLld -Destination (Join-Path $toolsBin 'rust-lld.exe')

$sourceLib = Join-Path $sysroot "lib\rustlib\$hostTriple\lib"
$targetLib = Join-Path $stage "tools\lib\rustlib\$hostTriple\lib"
New-Item -ItemType Directory -Force -Path $targetLib | Out-Null
foreach ($crate in @('core', 'alloc', 'compiler_builtins')) {
    Copy-OneMatch $sourceLib "lib$crate-*.rlib" $targetLib "lib$crate rlib"
    Copy-OneMatch $sourceLib "lib$crate-*.rmeta" $targetLib "lib$crate rmeta"
}

$licenses = Join-Path $stage 'licenses'
New-Item -ItemType Directory -Force -Path $licenses | Out-Null
$rustDoc = Join-Path $sysroot 'share\doc\rust'
$rustLicenseDir = Join-Path $rustDoc 'licenses'
if (-not (Test-Path -LiteralPath $rustLicenseDir -PathType Container)) { throw "找不到 Rust 许可证目录：$rustLicenseDir" }
Get-ChildItem -LiteralPath $rustLicenseDir -File | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $licenses $_.Name)
}
foreach ($copyright in @('COPYRIGHT.html', 'COPYRIGHT-library.html')) {
    $source = Join-Path $rustDoc $copyright
    if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "找不到 Rust 版权声明：$source" }
    Copy-Item -LiteralPath $source -Destination (Join-Path $licenses $copyright)
}
$bundledFiles = @(
    'tools/bin/rustc.exe',
    'tools/bin/rustc_driver-*.dll',
    'tools/bin/rust-lld.exe',
    "tools/lib/rustlib/$hostTriple/lib/libcore-*.rlib",
    "tools/lib/rustlib/$hostTriple/lib/libcore-*.rmeta",
    "tools/lib/rustlib/$hostTriple/lib/liballoc-*.rlib",
    "tools/lib/rustlib/$hostTriple/lib/liballoc-*.rmeta",
    "tools/lib/rustlib/$hostTriple/lib/libcompiler_builtins-*.rlib",
    "tools/lib/rustlib/$hostTriple/lib/libcompiler_builtins-*.rmeta"
)
$toolchainNotice = @(
    "Sylva $version Windows x64 bundled Rust toolchain subset",
    '',
    'The following upstream files are redistributed unmodified from the Rust toolchain.',
    'Source project: https://github.com/rust-lang/rust',
    'License information: https://www.rust-lang.org/policies/licenses',
    'Rust is dual-licensed under Apache-2.0 OR MIT. The bundled LLVM-based rust-lld',
    'is subject to Apache-2.0 WITH LLVM-exception and the upstream Rust copyright notice.',
    'See COPYRIGHT.html, COPYRIGHT-library.html, and the license texts in this directory.',
    '',
    'rustc --version --verbose:',
    ($verboseLines -join "`n"),
    '',
    'Bundled file patterns:'
) + ($bundledFiles | ForEach-Object { "- $_" })
[IO.File]::WriteAllLines((Join-Path $licenses 'RUST-TOOLCHAIN.txt'), [string[]]$toolchainNotice, [Text.UTF8Encoding]::new($false))

$manifestLines = New-Object 'System.Collections.Generic.List[string]'
$stageFull = [IO.Path]::GetFullPath($stage)
$files = Get-ChildItem -LiteralPath $stage -Recurse -File | Sort-Object FullName
foreach ($file in $files) {
    $relative = $file.FullName.Substring($stageFull.Length).TrimStart('\', '/').Replace('\', '/')
    $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $manifestLines.Add("$hash  $relative")
}
[IO.File]::WriteAllLines((Join-Path $stage 'SHA256SUMS.txt'), $manifestLines.ToArray(), [Text.UTF8Encoding]::new($false))

Add-Type -AssemblyName System.IO.Compression.FileSystem
# Prefer SmallestSize when the host .NET runtime supports it (PowerShell 7); Windows PowerShell 5.1 falls back to Optimal.
$compressionLevel = [IO.Compression.CompressionLevel]::Optimal
if ([Enum]::GetNames([IO.Compression.CompressionLevel]) -contains 'SmallestSize') {
    $compressionLevel = [Enum]::Parse([IO.Compression.CompressionLevel], 'SmallestSize')
}
[IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, $compressionLevel, $true)
$zipHash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText($zipHashFile, "$zipHash  $(Split-Path -Leaf $zip)`n", [Text.UTF8Encoding]::new($false))

if (-not $SkipSmokeTest) {
    $verifyRoot = Join-Path ([IO.Path]::GetTempPath()) ("Sylva 发布 验证 " + [guid]::NewGuid().ToString('N'))
    $verifyFull = [IO.Path]::GetFullPath($verifyRoot)
    $tempFull = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
    if (-not $verifyFull.StartsWith($tempFull, [StringComparison]::OrdinalIgnoreCase)) {
        throw "验证目录不在临时目录内：$verifyRoot"
    }
    $savedEnv = @{}
    $envNames = @('PATH', 'RUSTUP_HOME', 'CARGO_HOME', 'RUSTC', 'SYLVA_RUSTC', 'SYLVA_RUST_LLD', 'CC', 'SYLVA_CC')
    foreach ($name in $envNames) { $savedEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
    try {
        New-Item -ItemType Directory -Force -Path $verifyFull | Out-Null
        [IO.Compression.ZipFile]::ExtractToDirectory($zip, $verifyFull)
        $extracted = Join-Path $verifyFull $packageName
        $portableCompiler = Join-Path $extracted 'sylva.exe'
        $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
        foreach ($name in @('RUSTUP_HOME', 'CARGO_HOME', 'RUSTC', 'SYLVA_RUSTC', 'SYLVA_RUST_LLD', 'CC', 'SYLVA_CC')) {
            Remove-Item -Path "Env:$name" -ErrorAction SilentlyContinue
        }
        $versionOutput = (& $portableCompiler --version 2>&1 | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or $versionOutput -ne "sylva $version") {
            throw "独立包 --version 验证失败：$versionOutput"
        }
        $exampleSource = Join-Path $extracted 'examples\language_tour.syl'
        $checkOutput = (& $portableCompiler check $exampleSource 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $checkOutput -notmatch '检查通过') {
            throw "独立包 check 验证失败：$checkOutput"
        }
        $smokeDir = Join-Path $verifyFull '输出 目录'
        New-Item -ItemType Directory -Force -Path $smokeDir | Out-Null
        $smokeExe = Join-Path $smokeDir '示例 程序.exe'
        $runOutput = (& $portableCompiler run $exampleSource -o $smokeExe 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $runOutput -notmatch 'count=14' -or $runOutput -notmatch 'sum_to\(14\)=88') {
            throw "独立包 run 验证失败：$runOutput"
        }
        if (-not (Test-Path -LiteralPath $smokeExe -PathType Leaf)) { throw '独立包未生成 .exe' }
        $smokePdb = [IO.Path]::ChangeExtension($smokeExe, '.pdb')
        if (-not (Test-Path -LiteralPath $smokePdb -PathType Leaf)) { throw '独立包未生成 .pdb' }
        $directOutput = (& $smokeExe 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $directOutput -notmatch 'count=14' -or $directOutput -notmatch 'sum_to\(14\)=88') {
            throw "独立生成的程序直接运行失败：$directOutput"
        }
        $tensorSource = Join-Path $extracted 'examples\tensor_demo.syl'
        $tensorCheck = (& $portableCompiler check $tensorSource 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $tensorCheck -notmatch '检查通过') {
            throw "独立包 Tensor check 验证失败：$tensorCheck"
        }
        $tensorExe = Join-Path $smokeDir 'Tensor 演示.exe'
        $tensorRun = (& $portableCompiler run $tensorSource -o $tensorExe 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $tensorRun -notmatch 'tensor<f32, \(2, 4\)>' -or $tensorRun -notmatch 'tensor<f32, \(2, 2\)>' -or $tensorRun -notmatch 'batch_sum=2') {
            throw "独立包 Tensor run 验证失败：$tensorRun"
        }
        if (-not (Test-Path -LiteralPath $tensorExe -PathType Leaf)) { throw '独立包 Tensor Demo 未生成 .exe' }
        $tensorPdb = [IO.Path]::ChangeExtension($tensorExe, '.pdb')
        if (-not (Test-Path -LiteralPath $tensorPdb -PathType Leaf)) { throw '独立包 Tensor Demo 未生成 .pdb' }
        $tensorDirect = (& $tensorExe 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $tensorDirect -notmatch 'batch_sum=2') {
            throw "独立生成的 Tensor 程序直接运行失败：$tensorDirect"
        }
        $mathSource = Join-Path $extracted 'examples\tensor_math.syl'
        $mathCheck = (& $portableCompiler check $mathSource 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $mathCheck -notmatch '检查通过') {
            throw "独立包 Tensor 数学 check 验证失败：$mathCheck"
        }
        $mathExe = Join-Path $smokeDir 'Tensor 数学.exe'
        $mathRun = (& $portableCompiler run $mathSource -o $mathExe 2>&1 | Out-String)
        if ($LASTEXITCODE -ne 0 -or $mathRun -notmatch 'tensor<f64, \(4\)>' -or $mathRun -notmatch 'mean=') {
            throw "独立包 Tensor 数学 run 验证失败：$mathRun"
        }
        if (-not (Test-Path -LiteralPath $mathExe -PathType Leaf)) { throw '独立包 Tensor 数学示例未生成 .exe' }
        $mathPdb = [IO.Path]::ChangeExtension($mathExe, '.pdb')
        if (-not (Test-Path -LiteralPath $mathPdb -PathType Leaf)) { throw '独立包 Tensor 数学示例未生成 .pdb' }
        $unexpected = @(Get-ChildItem -LiteralPath $extracted -Recurse -File | Where-Object {
            $_.Name -eq 'Sylva_语言项目_PRD.docx' -or $_.FullName -match '\\\.git\\' -or $_.FullName -match '\\target\\'
        })
        if ($unexpected.Count -gt 0) { throw "发布包包含禁止内容：$($unexpected[0].FullName)" }
        Write-Host "便携验证通过：纯 Windows PATH 环境下标量、Tensor Demo 与 Tensor 数学示例均可 check/run，已生成 exe 与 PDB。"
    } finally {
        foreach ($name in $envNames) {
            if ($null -ne $savedEnv[$name]) {
                [Environment]::SetEnvironmentVariable($name, $savedEnv[$name], 'Process')
            } else {
                [Environment]::SetEnvironmentVariable($name, $null, 'Process')
            }
        }
        if (Test-Path -LiteralPath $verifyFull) {
            if ([IO.Path]::GetFullPath($verifyFull).StartsWith($tempFull, [StringComparison]::OrdinalIgnoreCase)) {
                Remove-Item -LiteralPath $verifyFull -Recurse -Force
            }
        }
    }
}

$sizeMb = [Math]::Round((Get-Item -LiteralPath $zip).Length / 1MB, 1)
Write-Host "已生成发布包：$zip ($sizeMb MB)"
Write-Host "SHA-256：$zipHash"
Write-Host "校验文件：$zipHashFile"
