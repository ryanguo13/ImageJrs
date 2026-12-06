param(
    [Parameter(Mandatory)]
    [string] $ScratchDirectory,
    [ValidateRange(1, 101)]
    [int] $Repetitions = 9
)

$ErrorActionPreference = 'Stop'
$testData = Split-Path -Parent $PSScriptRoot
$core = (Resolve-Path -LiteralPath (Join-Path $testData '../crates/imagejrs-core')).Path.Replace('\', '/')
$scratch = (New-Item -ItemType Directory -Path $ScratchDirectory).FullName
$project = (New-Item -ItemType Directory -Path (Join-Path $scratch probe)).FullName
$samples = Join-Path $scratch samples
$ucrt = Join-Path $env:TEMP 'imagejrs-gui-m0-20261126/ucrt64/bin'
if (Test-Path -LiteralPath $ucrt) {
    $env:Path = "$ucrt$([IO.Path]::PathSeparator)$env:Path"
}

uv run --offline --no-project --python 3.13 --with Pillow==12.2.0 -- python -B (Join-Path $testData m3_io_cases.py) $samples
if ($LASTEXITCODE -ne 0) { throw 'Case generation failed' }

$coreToml = ConvertTo-Json -InputObject $core -Compress
@"
[package]
name = "m3-io-probe"
version = "0.1.0"
edition = "2021"

[[bin]]
name = "m3-io-probe"
path = "probe.rs"

[dependencies]
imagejrs-core = { path = $coreToml }

[workspace]
"@ | Set-Content -LiteralPath (Join-Path $project Cargo.toml)
Copy-Item -LiteralPath (Join-Path $PSScriptRoot probe.rs) -Destination $project
$manifest = Join-Path $project Cargo.toml
$toolchain = '+stable-x86_64-pc-windows-gnu'
cargo $toolchain generate-lockfile --offline --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { throw 'Cannot lock external probe' }
cargo $toolchain build --release --offline --locked --manifest-path $manifest --target-dir (Join-Path $project target)
if ($LASTEXITCODE -ne 0) { throw 'External probe build failed' }
$probe = Join-Path $project 'target/release/m3-io-probe.exe'

function Read-ProbeLine($Process) {
    $read = $Process.StandardOutput.ReadLineAsync()
    if (!$read.Wait(10000) -or $null -eq $read.Result) {
        throw "Probe did not complete the read protocol (PID $($Process.Id))"
    }
    return $read.Result
}

function Invoke-Probe($Path, $Expected, $Reason = '') {
    $config = [Diagnostics.ProcessStartInfo]::new($probe)
    $config.UseShellExecute = $false
    $config.RedirectStandardInput = $true
    $config.RedirectStandardOutput = $true
    $config.RedirectStandardError = $true
    $config.ArgumentList.Add($Path)
    $config.ArgumentList.Add($Expected)
    $config.ArgumentList.Add($Reason)
    $process = [Diagnostics.Process]::Start($config)
    try {
        $errors = $process.StandardError.ReadToEndAsync()
        if ((Read-ProbeLine $process) -ne 'ready') { throw 'Unexpected probe handshake' }
        $process.Refresh()
        $before = $process.WorkingSet64
        $cpuBefore = $process.TotalProcessorTime
        $process.StandardInput.WriteLine('open')
        $elapsed = Read-ProbeLine $process
        $process.Refresh()
        $cpu = ($process.TotalProcessorTime - $cpuBefore).TotalMilliseconds
        $after = $process.WorkingSet64
        $peak = $process.PeakWorkingSet64
        $process.StandardInput.WriteLine('verify')
        $output = $process.StandardOutput.ReadToEndAsync()
        if (!$process.WaitForExit(10000)) { throw 'Probe validation timed out' }
        if ($process.ExitCode -ne 0) { throw $errors.Result }
        [pscustomobject]@{
            File = Split-Path -Leaf $Path
            WallUs = [double]::Parse($elapsed, [Globalization.CultureInfo]::InvariantCulture)
            CpuMs = $cpu
            BeforeBytes = $before
            WorkingSetBytes = $after
            PeakWorkingSetBytes = $peak
            Result = $output.Result.Trim()
        }
    } finally {
        if (!$process.HasExited) { $process.Kill() }
        $process.Dispose()
    }
}

$controls = @(
    @($testData, 'calibration-slide-16bit.tif', 'small'),
    @($testData, 'u16-defaults.tif', 'small'),
    @($testData, 'u16-be.tif', 'small'),
    @($testData, 'u16-multistrip.tif', 'multistrip'),
    @($testData, 'u16-be-multistrip.tif', 'multistrip'),
    @($testData, 'u16-multipage.tif', 'unsupported', 'additional IFD'),
    @($samples, 'axis-limit.tif', 'axis'),
    @($samples, 'file-limit.tif', 'small'),
    @($samples, 'over-axis.tif', 'limit', '32769'),
    @($samples, 'description.tif', 'unsupported', 'ImageDescription'),
    @($samples, 'calibration.tif', 'unsupported', 'spatial calibration'),
    @($samples, 'compression.tif', 'unsupported', 'Compression'),
    @($samples, 'bigtiff-II.tif', 'unsupported', 'BigTIFF'),
    @($samples, 'bigtiff-MM.tif', 'unsupported', 'BigTIFF'),
    @($samples, 'bad-orientation-count.tif', 'corrupt', 'type or count'),
    @($samples, 'overlapping-tables.tif', 'corrupt', 'overlapping'),
    @($samples, 'external-table-out-of-file.tif', 'corrupt', 'strip table extends'),
    @($samples, 'short-ifd.tif', 'corrupt', 'directory extends')
)
$baselines = @(
    @('limit-le.tif', 'large'),
    @('limit-be.tif', 'large'),
    @('over-pixels.tif', 'limit', '4096 × 4097'),
    @('over-file.tif', 'limit', 'encoded file exceeds')
)

$measurements = foreach ($control in $controls) {
    Invoke-Probe (Join-Path $control[0] $control[1]) $control[2] $control[3]
}
$measurements | Format-Table -AutoSize

# Warm up on each file, then alternate cases across fresh child processes.
foreach ($baseline in $baselines) {
    $null = Invoke-Probe (Join-Path $samples $baseline[0]) $baseline[1] $baseline[2]
}
$measurements = for ($trial = 1; $trial -le $Repetitions; $trial++) {
    foreach ($baseline in $baselines) {
        Invoke-Probe (Join-Path $samples $baseline[0]) $baseline[1] $baseline[2]
    }
}
$measurements | Export-Csv -NoTypeInformation -LiteralPath (Join-Path $scratch baseline.csv)
$measurements | Format-Table -AutoSize
