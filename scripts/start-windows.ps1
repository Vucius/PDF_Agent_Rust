[CmdletBinding()]
param(
    [ValidateSet('Start','Prepare','Smoke','Test')][string]$Mode = 'Start',
    [string]$PaperDirectory,
    [switch]$Handwriting
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$cache = Join-Path $root '.pdf-agent-runtime'
$oldHandwriting = $env:PDF_AGENT_HANDWRITING_DIR
$oldModels = $env:PDF_AGENT_MODELS_DIR
$oldPdfium = $env:PDFIUM_DYNAMIC_LIB_PATH
$oldStrict = $env:PDF_AGENT_REQUIRE_PDFIUM
$ProgressPreference = 'SilentlyContinue'

function Assert-AssetHash([string]$Path, [string]$Expected) {
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash -ne $Expected) {
        throw "Checksum mismatch for $Path. File left untouched. Check the cache before retrying."
    }
}

# Optional Screen2TeX-Student-104M weights (CC BY-NC-SA 4.0), never bundled.
function Initialize-Handwriting {
    Write-Host 'Handwriting mode uses Screen2TeX-Student-104M (CC BY-NC-SA 4.0, non-commercial use only).'
    $dir = Join-Path $cache 'screen2tex-104m'
    $revision = '669316ba1d567edcafa84034f6b491aeef4b9f22'
    $files = @{
        'LICENSE' = 'a3b63cd6e7f9e03ed6775719fe1251558f4425a8b99f5515f5e8a9db55e70675'
        'encoder.int8.onnx' = '171d2c05206d54c70c47294932f1c15b8adfaa053d176f4f2701a43e1805dfe2'
        'decoder.int8.onnx' = 'e78df474d9f632a7981112701a2eabd8ccc44a901f7dfd153bdfe049d5a55732'
        'vocab.json' = '73dc7da16695f2f4d959ef5cb7e684946af61af6f3c65613e191144775d77cbe'
    }
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    foreach ($file in $files.Keys) {
        $path = Join-Path $dir $file
        if (-not (Test-Path -LiteralPath $path)) {
            $part = "$path.$PID.part"
            $uri = "https://huggingface.co/wei2hu0/screen2tex-student-104m/resolve/$revision/$file"
            Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $part -TimeoutSec 240
            Assert-AssetHash $part $files[$file]
            Move-Item -LiteralPath $part -Destination $path
        }
        Assert-AssetHash $path $files[$file]
    }
    $env:PDF_AGENT_HANDWRITING_DIR = $dir
}

function Initialize-Pdfium {
    $dir = Join-Path $cache 'pdfium-8244'
    $dll = Join-Path $dir 'bin\pdfium.dll'
    $archive = Join-Path $dir 'pdfium-win-x64.tgz'
    if (-not (Test-Path -LiteralPath $dll -PathType Leaf)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
        $hash = '10B05C6ADD7E0CDC5D675321B794215356C3EC48BFF410C673D62A83538B798B'
        if (-not (Test-Path -LiteralPath $archive)) {
            Write-Host 'Downloading PDFium for Windows x64...'
            $part = "$archive.$PID.part"
            $url = 'https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8244/pdfium-win-x64.tgz'
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $part -TimeoutSec 120
            Assert-AssetHash $part $hash
            Move-Item -LiteralPath $part -Destination $archive
        }
        Assert-AssetHash $archive $hash
        & tar.exe -xzf $archive -C $dir bin/pdfium.dll LICENSE VERSION
        if ($LASTEXITCODE) { throw 'PDFium extraction failed.' }
    }
    Assert-AssetHash $dll 'F8CEA576810EEEC19BB58C26A9119759C50D9E418D6BE39057E6B1437EF7F760'
    $env:PDFIUM_DYNAMIC_LIB_PATH = $dll
}

if ($PaperDirectory) {
    if ($Mode -ne 'Test') { throw '-PaperDirectory requires -Mode Test.' }
    $PaperDirectory = (Resolve-Path -LiteralPath $PaperDirectory).Path
}
Push-Location -LiteralPath $root
try {
    if (-not [Environment]::Is64BitProcess) { throw 'Use 64-bit PowerShell on Windows x64.' }
    Initialize-Pdfium
    if ($Handwriting) { Initialize-Handwriting }
    $env:PDF_AGENT_MODELS_DIR = Join-Path $cache 'models'
    $env:PDF_AGENT_REQUIRE_PDFIUM = '1'
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $app = Join-Path $target 'debug\pdf_agent_app.exe'
    Write-Host 'Checking the desktop and CLI builds...'
    & cargo build --locked -p pdf_agent_app -p pdf_agent_cli
    if ($LASTEXITCODE) { throw 'Cargo build failed. Check Rust and MSVC build tools.' }
    & $app --prepare-runtime
    if ($LASTEXITCODE) { throw 'Runtime checks failed. See details above.' }
    if ($Mode -eq 'Test') {
        & cargo test --workspace --locked
        if ($LASTEXITCODE) { throw 'Workspace tests failed.' }
    }
    if ($Mode -in @('Smoke', 'Test')) {
        $result = & $app --smoke-test
        $result | Write-Output
        if ($LASTEXITCODE -or -not ($result -match '^GUI_SMOKE_OK ')) { throw 'Desktop smoke test failed.' }
    }
    if ($PaperDirectory) {
        $out = Join-Path $target ('quality-' + [guid]::NewGuid())
        & python scripts/check_markdown_quality.py $PaperDirectory $out --cli (Join-Path $target 'debug\pdf_agent_cli.exe')
        if ($LASTEXITCODE) { throw 'Markdown regression checks failed.' }
        Write-Host "Verified Markdown and assets: $out"
    }
    if ($Mode -eq 'Start') {
        & $app
        if ($LASTEXITCODE) { throw "Desktop exited with code $LASTEXITCODE." }
    }
} finally {
    Pop-Location
    $env:PDF_AGENT_HANDWRITING_DIR = $oldHandwriting
    $env:PDF_AGENT_MODELS_DIR = $oldModels
    $env:PDFIUM_DYNAMIC_LIB_PATH = $oldPdfium
    $env:PDF_AGENT_REQUIRE_PDFIUM = $oldStrict
}
