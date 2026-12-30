# Windows development launcher. Use -Screenshot <new.png> for a hidden preview.
param(
    [switch]$Tray,
    [ValidateNotNullOrEmpty()][string]$Screenshot,
    [switch]$BuildOnly,
    [ValidateSet('simple','pro','compact','narrow','phone','recorder','indicator','answer')][string]$Mode = 'simple',
    [ValidateSet('dictation','captions','assistant','transcript','settings','models','history','lexicon','developer')][string]$Page = 'dictation',
    [ValidateRange(0,16)][int]$Tab = 0,
    [ValidateRange(0,100)][int]$Frame = 45,
    [ValidateRange(0,10000)][int]$SampleMs = 0,
    [ValidateSet('none','supplement','tts','speaking','reasoning','answerhistory','answervoice','answerfold','answerdock','microphone','language','model','real','shortcut','assistantkey','interpret','interpreten','liveidle','livelanguage','liverun','livepreset','liveexport','liveobs','liveexpand','livecollapse','compose','backup','history','historysettings','rules','persona','try','processing','result','detail','provider','track','presets','ruleedit','rulebulk','rulefind','cloud','type','status','runs','benchmark','scene','duration','pointing','script','aligned','optimize','captionexport','cueedit','cueinsert','cuewave','spout','obs','obsposition','records','defaultmodel','onlinepolish','ocr','localcontextnotice','contextnotice','redactnotice','contextallowed','localonly','cloudonly','sdk','sdkadd','sdkpicker','addcloud','addcustom','customllm','addagent','addagentclaude','addagentcustom','acpready','acpclaude','llmpicker','volckeys','plugins','pluginpicker','pluginkey','orbmenu','modelimport','plugininstall','pluginremove','mt','mtpicker','switchmode','learning','evidence','draft','font','snippet','dialogue','export','summary','bilingual','translatedonly','unsupported','anchor','motion','fade','filter','color','palette','sensevoice','funasr','cohere','qwen','setupmodel','compare','comparisonfile','compareprogress','download','catalog','polishpacks','punctuation','unpin','textonly','sources','search','about','environment','cues','sound','hold','timing','sceneapps','scenelist','intent','intentpicker','intentopen','intentclose','intentlist','intentrow','polishtemplate','polishmanage','polishtrash','polishcopy','keepalive','meter','lab','injection','tuning','template','templates','source','trial','manage','clicks','gesture','direct','shake','startup','noinput','navigate','switchtab','guide0','guide1','guide2','guide3','guide4','guide5','guide6','guideslide','developer','collect','accent','theme')][string]$Popup = 'none',
    [switch]$Expanded,
    [switch]$Busy,
    [switch]$Dark
)
$ErrorActionPreference = 'Stop'
if ($BuildOnly -and ($Tray -or $Screenshot)) { throw 'BuildOnly cannot launch the tray or a preview.' }
if ($Screenshot -and $Mode -eq 'phone' -and $Page -ne 'dictation') { throw 'Phone preview only supports the dictation page.' }
$common = git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE -ne 0) { throw 'Cannot locate the main checkout.' }
$root = Split-Path $common
$previousTarget = $env:CARGO_TARGET_DIR
$previousModels = $env:SAYIT_DEV_MODELS
$exe = $asrRuntime = $null
try {
    $env:CARGO_TARGET_DIR = Join-Path $root 'src-tauri/target'
    $env:SAYIT_DEV_MODELS = Join-Path $root 'model-packs/files'
    $target = Join-Path $env:CARGO_TARGET_DIR 'nsh'
    $localTarget = Join-Path $PSScriptRoot 'target'
    # On installations which ignore CARGO_TARGET_DIR, keep artifacts on the same volume.
    if (!(Test-Path -LiteralPath $localTarget)) {
        [IO.Directory]::CreateDirectory($target) | Out-Null
        New-Item -ItemType Junction -Path $localTarget -Target $target | Out-Null
    }
    $manifest = Join-Path $PSScriptRoot 'Cargo.toml'
    cargo build --locked --manifest-path $manifest --target-dir $target --message-format=json |
        ForEach-Object {
            $item = $_ | ConvertFrom-Json
            if ($item.reason -eq 'build-script-executed' -and $item.package_id -match '#transcribe-cpp-sys@') {
                $asrRuntime = Join-Path $item.out_dir 'bin'
            }
            if ($item.reason -eq 'compiler-message' -and $item.message.level -eq 'error') { Write-Host $item.message.rendered }
            if ($item.reason -eq 'compiler-artifact' -and $item.target.name -eq 'sayit-nsh' -and $item.executable) { $exe = $item.executable }
        }
    if ($LASTEXITCODE -ne 0 -or !$exe) { throw 'NSH build failed.' }
    $dir = Split-Path $exe
    $runtime = Join-Path $env:CARGO_TARGET_DIR 'debug'
    if (!$Screenshot) {
        $legacySdk = Join-Path $dir 'sayit-sdk.exe'
        if (Test-Path -LiteralPath $legacySdk) {
            Remove-Item -LiteralPath $legacySdk -Force -ErrorAction SilentlyContinue
        }
        $backend = Join-Path $PSScriptRoot '../src-tauri/Cargo.toml'
        $workerTarget = Join-Path $target 'sdk'
        $mcpBin = $null
        cargo build --locked --manifest-path $backend --bin sayit-mcp --target-dir $workerTarget --message-format=json |
            ForEach-Object {
                $item = $_ | ConvertFrom-Json
                if ($item.reason -eq 'compiler-message' -and $item.message.level -eq 'error') { Write-Host $item.message.rendered }
                if ($item.reason -eq 'compiler-artifact' -and $item.target.name -eq 'sayit-mcp' -and $item.executable) { $mcpBin = $item.executable }
            }
        if ($LASTEXITCODE -ne 0 -or !$mcpBin) { throw 'MCP server build failed.' }
        $mcpDest = Join-Path $dir 'sayit-mcp.exe'
        if (!(Test-Path -LiteralPath $mcpDest) -or (Get-Item -LiteralPath $mcpBin).LastWriteTimeUtc -ne (Get-Item -LiteralPath $mcpDest).LastWriteTimeUtc) {
            Copy-Item -LiteralPath $mcpBin -Destination $mcpDest
        }
        # 确保 sayit-llm.exe 与当前检出/worktree 的 src-tauri/llm-engine 源码同步（源码未变时毫秒级跳过）。
        $checkoutRoot = Split-Path $PSScriptRoot
        $llmBuilder = Join-Path $checkoutRoot 'scripts/build-llm-engine.mjs'
        if (Test-Path -LiteralPath $llmBuilder) {
            Push-Location $checkoutRoot
            try {
                node $llmBuilder
                if ($LASTEXITCODE -ne 0) { throw 'LLM engine build failed.' }
            } finally {
                Pop-Location
            }
        }
    }
} finally {
    $env:CARGO_TARGET_DIR = $previousTarget
    $env:SAYIT_DEV_MODELS = $previousModels
}
$libraries = @('sherpa-onnx-c-api.dll','onnxruntime.dll','onnxruntime_providers_shared.dll','sayit-llm.exe','transcribe.dll','ggml.dll','ggml-base.dll')
if (!$asrRuntime) { throw 'Cannot find the compiled transcribe.cpp runtime.' }
$libraries += Get-ChildItem -LiteralPath $asrRuntime -Filter 'ggml-*.dll' -File | Where-Object Name -ne 'ggml-base.dll' | Select-Object -ExpandProperty Name
$checkoutRoot = Split-Path $PSScriptRoot
$llmCandidates = @(
    (Join-Path $checkoutRoot 'src-tauri/binaries/sayit-llm-x86_64-pc-windows-msvc.exe'),
    (Join-Path $root 'src-tauri/binaries/sayit-llm-x86_64-pc-windows-msvc.exe'),
    (Join-Path $root 'src-tauri/target/release/sayit-llm.exe'),
    (Join-Path $runtime 'sayit-llm.exe')
)
foreach ($name in $libraries) {
    $source = if ($name -eq 'transcribe.dll' -or $name -like 'ggml*.dll') {
        Join-Path $asrRuntime $name
    } elseif ($name -eq 'sayit-llm.exe') {
        ($llmCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1)
    } else {
        Join-Path $runtime $name
    }
    $dest = Join-Path $dir $name
    if ($source -and (Test-Path -LiteralPath $source)) {
        if (!(Test-Path -LiteralPath $dest) -or (Get-Item -LiteralPath $source).LastWriteTimeUtc -ne (Get-Item -LiteralPath $dest).LastWriteTimeUtc) {
            Copy-Item -LiteralPath $source -Destination $dest
        }
    } elseif ($name -ne 'sayit-llm.exe' -and !(Test-Path -LiteralPath $dest)) {
        throw "Missing $name in src-tauri/target/debug. Prepare the Windows speech runtime first."
    }
}
$contextProbeCandidates = @(
    (Join-Path $checkoutRoot 'src-tauri/binaries/context-probe-x86_64-pc-windows-msvc.exe'),
    (Join-Path $root 'src-tauri/binaries/context-probe-x86_64-pc-windows-msvc.exe'),
    (Join-Path $root 'src-tauri/target/release/context-probe.exe'),
    (Join-Path $runtime 'context-probe.exe')
)
$contextProbeSource = $contextProbeCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if ($contextProbeSource) {
    $contextProbeDest = Join-Path $dir 'context-probe.exe'
    if (!(Test-Path -LiteralPath $contextProbeDest) -or (Get-Item -LiteralPath $contextProbeSource).LastWriteTimeUtc -ne (Get-Item -LiteralPath $contextProbeDest).LastWriteTimeUtc) {
        Copy-Item -LiteralPath $contextProbeSource -Destination $contextProbeDest
    }
}
if ($BuildOnly) {
    Write-Output $exe
    return
}
if ($Screenshot) {
    $out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Screenshot)
    if (Test-Path -LiteralPath $out) { throw 'Choose a new output file.' }
    $theme = if ($Dark) { 'dark' } else { 'light' }
    $state = if ($Expanded) { 'expanded' } else { 'default' }
    $activity = if ($Busy) { 'busy' } else { 'idle' }
    $process = Start-Process -FilePath $exe -WindowStyle Hidden -ArgumentList "--screenshot ""$out"" $Mode $Page $theme $Tab $SampleMs $state $Frame $activity $Popup" -PassThru -Wait
    if ($process.ExitCode -ne 0) { throw 'Preview failed.' }
    Write-Output $out
} elseif ($Tray) {
    Start-Process -FilePath $exe -WindowStyle Hidden -ArgumentList '--tray'
} else {
    # Explicitly requested interactive application.
    Start-Process -FilePath $exe
}
