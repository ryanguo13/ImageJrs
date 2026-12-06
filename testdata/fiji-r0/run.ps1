# Run in the Windows interactive desktop used for the Fiji comparison.
param(
    [Parameter(Mandatory)][string]$Launcher,
    [string]$Inputs = 'target/fiji-r0/inputs',
    [string]$Output = 'target/fiji-r0/results',
    [ValidateSet('Reference', 'Performance', 'Desktop', 'Batch', 'Compare', 'Alternate', 'R2Fixtures', 'R2Verify', 'DesktopPaired', 'DesktopReplay')][string]$Phase = 'Reference',
    [string]$FijiOutput = 'target/fiji-r0/perf',
    [string]$RustBenchmark = 'target/release/examples/fiji_benchmark.exe',
    [string]$Viewer = 'target/release/imagejrs-viewer.exe'
)

$ErrorActionPreference = 'Stop'
$Launcher = (Resolve-Path -LiteralPath $Launcher).Path
$env:IMAGEJRS_R0_INPUTS = (Resolve-Path -LiteralPath $Inputs).Path
$Output = (New-Item -Force -ItemType Directory $Output).FullName
$env:IMAGEJRS_R0_OUTPUT = $Output
$LauncherDir = Split-Path -Parent $Launcher
$Java = (Get-ChildItem -LiteralPath (Join-Path $LauncherDir 'java') -Recurse -Filter java.exe |
    Select-Object -First 1).FullName
if (!$Java) { throw 'Bundled Java was not found' }

function Start-Fiji([string]$Name, [string[]]$Arguments) {
    $options = @{
        FilePath = $Launcher
        WorkingDirectory = $LauncherDir
        RedirectStandardOutput = Join-Path $Output "$Name.stdout.log"
        RedirectStandardError = Join-Path $Output "$Name.stderr.log"
        PassThru = $true
    }
    $options.ArgumentList = @('--jaunch-skip-console-check', '--allow-multiple', '-Dimagej.updater.disableAutocheck=true', '--') + $Arguments
    Start-Process @options
}

function Wait-Result($Process, [string]$Marker, [int]$Seconds) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (-not (Test-Path -LiteralPath $Marker)) {
        if ($Process.HasExited) { throw "Fiji exited with code $($Process.ExitCode) before writing $Marker" }
        if ($timer.Elapsed.TotalSeconds -gt $Seconds) { throw "Timed out waiting for $Marker" }
        Start-Sleep -Milliseconds 60
    }
}

function Stop-Fiji($Process) {
    if (!$Process.HasExited) {
        $null = $Process.CloseMainWindow()
        if (!$Process.WaitForExit(3000)) { Stop-Process -Id $Process.Id }
    }
}

function Start-Script([string]$Name, [string]$Script, [string[]]$Options) {
    $path = Join-Path $PSScriptRoot $Script
    $arguments = @('--add-opens=java.base/java.lang=ALL-UNNAMED',
        '-Dimagej.updater.disableAutocheck=true', ('"-Dij.dir={0}"' -f $LauncherDir),
        ('"-Dplugins.dir={0}"' -f $LauncherDir), '-Xmx4g') +
        $Options + @('-cp', ('"{0}/jars/*"' -f $LauncherDir), 'net.imagej.Main',
            '--run', ('"{0}"' -f $path))
    Start-Process -FilePath $Java -WorkingDirectory $LauncherDir -ArgumentList $arguments `
        -RedirectStandardOutput (Join-Path $Output "$Name.stdout.log") `
        -RedirectStandardError (Join-Path $Output "$Name.stderr.log") -PassThru
}

if ($Phase -eq 'Reference') {
    $marker = Join-Path $Output 'reference-complete.txt'
    if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
    $fiji = Start-Script 'reference' 'reference.groovy' @()
    try { Wait-Result $fiji $marker 180 }
    finally {
        Stop-Fiji $fiji
    }
    return
}

if ($Phase -eq 'Compare') {
    $env:IMAGEJRS_R0_FIJI_OUTPUT = (Resolve-Path -LiteralPath $FijiOutput).Path
    $marker = Join-Path $Output 'projection-verified.txt'
    if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
    $fiji = Start-Script 'compare' 'compare.groovy' @('-Djava.awt.headless=true')
    try { Wait-Result $fiji $marker 90 }
    finally { Stop-Fiji $fiji }
    return
}

if ($Phase -in 'R2Fixtures','R2Verify') {
    $env:IMAGEJRS_R0_SCENARIO = if ($Phase -eq 'R2Verify') { 'r2-verify' } else { 'r2-fixtures' }
    if ($Phase -eq 'R2Verify') { $env:IMAGEJRS_R0_FIJI_OUTPUT = (Resolve-Path -LiteralPath $FijiOutput).Path }
    $marker = Join-Path $Output 'r2-complete.txt'
    if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
    $fiji = Start-Script $Phase 'r2-reference.groovy' @('-Djava.awt.headless=true')
    try { Wait-Result $fiji $marker 90 }
    finally { Stop-Fiji $fiji }
    return
}

if ($Phase -eq 'Alternate') {
    $rust = (Resolve-Path -LiteralPath $RustBenchmark).Path
    $timing = Join-Path $Output 'alternating.csv'
    'scenario,app,trial,process_ms,work_ms,peak_working_set_bytes' | Set-Content -Encoding utf8 $timing
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    foreach ($trial in 0..10) {
        foreach ($scenario in 'projection','batch') {
            $apps = if ($trial % 2 -eq 0) { 'Fiji','Rust' } else { 'Rust','Fiji' }
            foreach ($app in $apps) {
                $run = (New-Item -ItemType Directory -Force (Join-Path $Output "$trial-$scenario-$app")).FullName
                $env:IMAGEJRS_R0_OUTPUT = $run
                $env:IMAGEJRS_R0_SCENARIO = $scenario
                $product = Join-Path $run $(if ($scenario -eq 'batch') { 'batch.csv' } else { 'projection-output.tif' })
                if (Test-Path -LiteralPath $product) { Remove-Item -LiteralPath $product }
                $clock = [Diagnostics.Stopwatch]::StartNew()
                if ($app -eq 'Fiji') {
                    $process = Start-Script "$trial-$scenario-Fiji" 'benchmark.groovy' @('-Djava.awt.headless=true')
                } else {
                    $process = Start-Process -FilePath $rust -WindowStyle Hidden -PassThru -ArgumentList @(
                        $scenario, ('"{0}"' -f $env:IMAGEJRS_R0_INPUTS), ('"{0}"' -f $product)
                    ) -RedirectStandardOutput (Join-Path $run 'timing.txt') -RedirectStandardError (Join-Path $run 'error.log')
                }
                $null = $process.Handle
                $peak = 0L
                while (!$process.WaitForExit(5)) {
                    try {
                        $process.Refresh()
                        $peak = [Math]::Max($peak, $process.PeakWorkingSet64)
                    } catch [InvalidOperationException] {}
                    if ($clock.Elapsed.TotalSeconds -gt 180) {
                        Stop-Fiji $process
                        throw "$app $scenario trial $trial timed out"
                    }
                }
                $process.WaitForExit()
                if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath $product)) {
                    throw "$app $scenario trial $trial failed"
                }
                $work = if ($scenario -eq 'projection') {
                    $name = if ($app -eq 'Fiji') { 'projection-inside-ms.txt' } else { 'timing.txt' }
                    (Get-Content -LiteralPath (Join-Path $run $name) -Raw).Trim()
                } else { '' }
                $elapsed = $clock.Elapsed.TotalMilliseconds.ToString('F4', $invariant)
                "$scenario,$app,$trial,$elapsed,$work,$peak" | Add-Content -LiteralPath $timing -Encoding utf8
            }
        }
    }
    return
}

. (Join-Path $PSScriptRoot '../../crates/imagejrs-viewer/tests/windows-smoke.ps1') -HelpersOnly -Viewer $Viewer
if ($Phase -eq 'DesktopReplay') {
    $trialFile = Join-Path $Output 'desktop-replay.csv'
    'app,trial,startup_ms,startup_peak_working_set_bytes,open_ms,traverse_ms,browse_peak_working_set_bytes' |
        Set-Content -Encoding utf8 $trialFile
    $runner = Join-Path $PSScriptRoot '../../crates/imagejrs-viewer/tests/windows-r1-smoke.ps1'
    foreach ($trial in 0..10) {
        $apps = if ($trial % 2 -eq 0) { 'Fiji','Rust' } else { 'Rust','Fiji' }
        foreach ($app in $apps) {
            $directory = (New-Item -ItemType Directory -Force (Join-Path $Output "$trial-$app")).FullName
            $options = @('-DesktopTiming', '-WheelReplay', '-Viewer', $Viewer, '-Inputs', $env:IMAGEJRS_R0_INPUTS, '-Output', $directory)
            if ($app -eq 'Fiji') { $options += @('-FijiDesktop', $Launcher) }
            foreach ($attempt in 1..3) {
                $psExe = if (Get-Command pwsh -ErrorAction SilentlyContinue) { 'pwsh' } else { 'powershell.exe' }
                & $psExe -NoProfile -File $runner @options *> (Join-Path $directory "attempt-$attempt.log")
                if (!$LASTEXITCODE) { break }
                Write-Host "Discarded $app desktop trial $trial attempt $attempt"
            }
            if ($LASTEXITCODE) { throw "$app desktop trial $trial failed after three attempts" }
            $row = Import-Csv -LiteralPath (Join-Path $directory 'trial.csv')
            "$app,$trial,$($row.startup_ms),$($row.startup_peak_working_set_bytes),$($row.open_ms),$($row.traverse_ms),$($row.peak_working_set_bytes)" |
                Add-Content -LiteralPath $trialFile -Encoding utf8
        }
    }
    return
}
if ($Phase -eq 'DesktopPaired') {
    $trialFile = Join-Path $Output 'desktop-paired.csv'
    'app,trial,startup_ms,startup_peak_working_set_bytes,open_ms,traverse_ms,browse_peak_working_set_bytes' |
        Set-Content -Encoding utf8 $trialFile
    $runRust = Join-Path $PSScriptRoot '../../crates/imagejrs-viewer/tests/windows-r1-smoke.ps1'
    $env:IMAGEJRS_R0_SCENARIO = 'browse'
    foreach ($trial in 0..10) {
        $apps = if ($trial % 2 -eq 0) { 'Fiji','Rust' } else { 'Rust','Fiji' }
        foreach ($app in $apps) {
            $directory = (New-Item -ItemType Directory -Force (Join-Path $Output "$trial-$app")).FullName
            $env:IMAGEJRS_R0_OUTPUT = $directory
            if ($app -eq 'Rust') {
                foreach ($attempt in 1..3) {
                    $psExe = if (Get-Command pwsh -ErrorAction SilentlyContinue) { 'pwsh' } else { 'powershell.exe' }
                    & $psExe -NoProfile -File $runRust -DesktopTiming -Inputs $env:IMAGEJRS_R0_INPUTS -Output $directory *> (Join-Path $directory "attempt-$attempt.log")
                    if (!$LASTEXITCODE) { break }
                    Write-Host "Discarded Rust desktop trial $trial attempt $attempt"
                }
                if ($LASTEXITCODE) { throw "Rust desktop trial $trial failed after three attempts" }
                $row = Import-Csv -LiteralPath (Join-Path $directory 'trial.csv')
                "$app,$trial,$($row.startup_ms),$($row.startup_peak_working_set_bytes),$($row.open_ms),$($row.traverse_ms),$($row.peak_working_set_bytes)" |
                    Add-Content -LiteralPath $trialFile -Encoding utf8
                continue
            }
            $watch = [Diagnostics.Stopwatch]::StartNew()
            $fiji = Start-Fiji "paired-startup-$trial" @()
            try {
                $null = Wait-For {
                    $fiji.Refresh()
                    $handle = [ImageJrsSmoke]::FindViewer([uint32] $fiji.Id, '(Fiji Is Just) ImageJ')
                    if ($handle -ne [IntPtr]::Zero -and $fiji.Responding) { $handle }
                } 'Fiji toolbar'
                $startup = $watch.Elapsed.TotalMilliseconds
                $peakStartup = $fiji.PeakWorkingSet64
            } finally { Stop-Fiji $fiji }
            $marker = Join-Path $directory 'browse.txt'
            if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
            $fiji = Start-Script "paired-browse-$trial" 'benchmark.groovy' @()
            try {
                Wait-Result $fiji $marker 90
                $peakBrowse = if (!$fiji.HasExited) { $fiji.PeakWorkingSet64 } else { 0 }
                $browse = (Get-Content -LiteralPath $marker -Raw).Trim()
            } finally { Stop-Fiji $fiji }
            "$app,$trial,$startup,$peakStartup,$browse,$peakBrowse" | Add-Content -LiteralPath $trialFile -Encoding utf8
        }
    }
    return
}

$times = Join-Path $Output 'fiji-process-timing.csv'
if ($Phase -eq 'Performance' -or !(Test-Path -LiteralPath $times)) {
    'scenario,trial,ms,peak_working_set_bytes' | Set-Content -Encoding utf8 $times
}
if ($Phase -eq 'Performance') {
  for ($trial = 0; $trial -le 10; $trial++) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $fiji = Start-Fiji "startup-$trial" @()
    try {
        # The window must be visible, responsive, and wide enough to contain the toolbar.
        $null = Wait-For {
            $fiji.Refresh()
            $handle = [ImageJrsSmoke]::FindViewer([uint32] $fiji.Id, '(Fiji Is Just) ImageJ')
            if ($handle -and [ImageJrsSmoke]::IsWindowVisible($handle) -and $fiji.Responding) {
                $root = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
                if ($root.Current.Name -match 'Fiji|ImageJ' -and $root.Current.BoundingRectangle.Width -gt 400) { $handle }
            }
        } 'Fiji toolbar'
        Add-Content -Encoding utf8 $times ('startup,{0},{1},{2}' -f $trial, $watch.Elapsed.TotalMilliseconds, $fiji.PeakWorkingSet64)
    } finally {
        if (!$fiji.HasExited) {
            $null = $fiji.CloseMainWindow()
            if (!$fiji.WaitForExit(8000)) { Stop-Process -Id $fiji.Id }
        }
    }
  }
}

if ($Phase -in 'Performance','Desktop') {
$env:IMAGEJRS_R0_SCENARIO = 'desktop'
$marker = Join-Path $Output 'benchmark-complete.txt'
if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker }
$fiji = Start-Script 'desktop' 'benchmark.groovy' @()
try {
    Wait-Result $fiji $marker 600
    $fiji.Refresh()
    Add-Content -Encoding utf8 $times ('desktop_peak,0,,{0}' -f $fiji.PeakWorkingSet64)
} finally {
    if (!$fiji.HasExited) {
        $null = $fiji.CloseMainWindow()
        if (!$fiji.WaitForExit(8000)) { Stop-Process -Id $fiji.Id }
    }
}
}

if ($Phase -in 'Performance','Batch') {
$env:IMAGEJRS_R0_SCENARIO = 'batch'
for ($trial = 0; $trial -le 10; $trial++) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $fiji = Start-Script "batch-$trial" 'benchmark.groovy' @('-Djava.awt.headless=true')
    $peak = 0
    while (!$fiji.WaitForExit(15)) {
        $fiji.Refresh()
        $peak = [Math]::Max($peak, $fiji.PeakWorkingSet64)
        if ($watch.Elapsed.TotalSeconds -gt 180) {
            Stop-Process -Id $fiji.Id
            throw 'Fiji batch timed out'
        }
    }
    if ($fiji.ExitCode -ne 0) { throw "Fiji batch exited with code $($fiji.ExitCode)" }
    if (!(Test-Path -LiteralPath (Join-Path $Output 'batch-inside-ms.txt'))) { throw 'Fiji batch output missing' }
    Add-Content -Encoding utf8 $times ('batch,{0},{1},{2}' -f $trial, $watch.Elapsed.TotalMilliseconds, $peak)
}
}
