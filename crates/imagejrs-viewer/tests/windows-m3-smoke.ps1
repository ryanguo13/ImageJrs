# Run with PowerShell 7 from the repository root after building the viewer and window_smoke example.
param(
    [string]$Viewer = 'target/debug/imagejrs-viewer.exe',
    [string]$Harness = 'target/debug/examples/window_smoke.exe',
    [string]$Fixture = 'testdata/calibration-slide-16bit.tif'
)

. (Join-Path $PSScriptRoot 'windows-smoke.ps1') -HelpersOnly -Viewer $Viewer -Harness $Harness -Fixture $Fixture

function Find-PathField([string]$Name) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $nameCondition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $editCondition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Edit)
    $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.AndCondition]::new($nameCondition, $editCondition))
}

function Use-Path([string]$Field, [string]$Path, [string]$Button) {
    Assert-Pid
    $patternId = [System.Windows.Automation.ValuePattern]::Pattern
    $edit = Wait-For { Find-PathField $Field } "$Field edit field"
    $edit.GetCurrentPattern($patternId).SetValue($Path)
    $null = Wait-For { $edit.GetCurrentPattern($patternId).Current.Value -ceq $Path } "$Field to receive $Path"
    Invoke-Button $Button
}

function Get-Level([string]$Name) {
    $slider = Wait-For { Find-Element $Name } "$Name slider"
    $slider.GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value
}

function Click-Slider([string]$Name, [double]$Fraction) {
    $element = Wait-For { Find-Element $Name } "$Name slider"
    $rect = $element.Current.BoundingRectangle
    $point = [ImageJrsSmoke+Point]::new()
    $point.X = [int]($rect.Left + $rect.Width * $Fraction)
    $point.Y = [int]($rect.Top + $rect.Height / 2)
    Click-Pointer (Client-Point $point)
}

function Assert-Levels([int]$Black, [int]$White) {
    $observedBlack = Get-Level 'Black'
    $observedWhite = Get-Level 'White'
    if ($observedBlack -ne $Black -or $observedWhite -ne $White) {
        throw "Expected black $Black and white $White, received $observedBlack and $observedWhite"
    }
    Write-Host "Black $observedBlack / White $observedWhite"
}

function Assert-SessionError([string]$Path, [string]$Reason) {
    Use-Path 'Session path' $Path 'Open Session'
    $errorLabel = (Wait-Label "Could not open session $Path. " -Prefix).Current.Name
    if ($errorLabel -notmatch $Reason) {
        throw "Expected $Path and '$Reason' in the open error, received '$errorLabel'"
    }
    Assert-RestoredRoi
}

function Assert-RestoredRoi {
    $null = Wait-Label $sourceLabel -Prefix
    $null = Wait-Label $referenceRoi
    $null = Wait-Label 'Rectangle selection'
    Assert-Levels $black $white
}

function Assert-Fields($Record, [System.Collections.IDictionary]$Expected) {
    foreach ($field in $Expected.Keys) {
        if ($null -eq $Record.PSObject.Properties[$field] -or $Record.$field -cne $Expected[$field]) {
            throw "Expected $field '$($Expected[$field])', received '$($Record.$field)'"
        }
    }
}

$exe = (Resolve-Path -LiteralPath $Viewer).Path
$harnessExe = (Resolve-Path -LiteralPath $Harness).Path
$fixturePath = (Resolve-Path -LiteralPath $Fixture).Path
$fixtureHash = (Get-FileHash -LiteralPath $fixturePath -Algorithm SHA256).Hash
if ($fixtureHash -ne 'fd134a39ca58d4fd2554ab90c19032b6cc16e2d40e5d0764db22ce4669b6dc69') {
    throw 'The fixture differs from the documented 5 × 4 calibration TIFF'
}

# Independently compute the documented plane digest from the reference pixels, in row-major order.
$planeBytes = [IO.MemoryStream]::new()
$planeWriter = [IO.BinaryWriter]::new($planeBytes)
try {
    $planeWriter.Write([Text.Encoding]::ASCII.GetBytes("ImageJRS XY u16 v1`0"))
    $planeWriter.Write([uint32]5)
    $planeWriter.Write([uint32]4)
    $pixels = 0, 1, 255, 256, 65535, 7, 300, 1024, 4096, 60000, 42, 5000, 16384, 32773, 50000, 65534, 257, 8192, 49152, 12345
    foreach ($sample in $pixels) { $planeWriter.Write([uint16]$sample) }
    $planeHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($planeBytes.ToArray())).ToLowerInvariant()
} finally {
    $planeWriter.Dispose()
}

$files = [IO.Directory]::CreateTempSubdirectory('imagejrs-m3-smoke-').FullName
$source = Join-Path $files 'reference, calibrated.tif'
$sourceLabel = 'reference, calibrated.tif  •  X 5 × Y 4  •  u16'
$other = Join-Path $files 'other.TIFF'
$csv = Join-Path $files 'roi.csv'
$session = Join-Path $files 'roi.json'
$emptySession = Join-Path $files 'empty.json'
$malformedSession = Join-Path $files 'malformed.json'
$oldSession = Join-Path $files 'old.json'
$missingSession = Join-Path $files 'missing.json'
$changedSession = Join-Path $files 'changed.json'
$missingSource = Join-Path $files 'absent.tif'
$changedSource = Join-Path $files 'changed.tif'
$inputFile = Join-Path $files 'input.txt'
$staging = Join-Path $files 'input.tmp'
$referenceRoi = 'ROI [1, 4) × [1, 3) · Count 6 · Sum 59577 · Mean 9929.5 (source intensity units)'
$window = [IntPtr]::Zero
$process = $null
$oldDpi = [ImageJrsSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
try {
    [IO.File]::Copy($fixturePath, $source)
    [IO.File]::Copy($fixturePath, $other)
    $process = Start-Process -FilePath $harnessExe -ArgumentList ('"{0}" "{1}"' -f $inputFile, $source) -WindowStyle Hidden -PassThru
    $window = Find-Window 'ImageJRS Smoke'
    Assert-Pid
    $writerPid = $process.Id
    $exStyle = [ImageJrsSmoke]::GetWindowLongPtr($window, -20).ToInt64()
    $null = [ImageJrsSmoke]::SetWindowLongPtr($window, -20, [IntPtr]($exStyle -bor 0x08000000))
    $dpi = [ImageJrsSmoke]::GetDpiForWindow($window)
    $scale = $dpi / 96.0
    Write-Host "Native authoring process $writerPid, DPI $dpi"

    $null = Wait-Label $sourceLabel -Prefix
    $null = Wait-Label 'No rectangle selected'
    $fitZoom = (Wait-Label 'Zoom ' -Prefix).Current.Name
    Select-CanvasTool 'Rectangle ROI' 'Drag to select · scroll to zoom'
    $start = Client-Point (Image-Point 0.3 0.375)
    $end = Client-Point (Image-Point 0.7 0.625)
    Drag-Pointer $start $end
    $null = Wait-Label $referenceRoi
    Click-Slider 'Black' 0.2
    $null = Wait-For { (Get-Level 'Black') -gt 0 } 'black point above zero'
    Click-Slider 'White' 0.4
    $null = Wait-For { (Get-Level 'White') -lt 65535 } 'white point below full range'
    $black = Get-Level 'Black'
    $white = Get-Level 'White'
    Assert-Levels $black $white
    Probe $end 'Source pixel (3, 2) = 32773'
    Send-Input wheel $end 1
    $null = Wait-For { (Find-Element 'Zoom ' -Prefix).Current.Name -ne $fitZoom } 'zoom to change'
    $null = Wait-Label $referenceRoi

    Use-Path 'CSV path' $csv 'Export CSV'
    $null = Wait-Label "Exported ROI CSV $csv"
    Use-Path 'Session path' $session 'Save Session'
    $null = Wait-Label "Saved session $session"
    $savedZoom = (Wait-Label 'Zoom ' -Prefix).Current.Name
    if ($savedZoom -eq $fitZoom) { throw 'Authoring view lost its zoom before saving' }
    Invoke-Button 'Fit'
    $fitted = Wait-For {
        $zoom = Find-Element 'Zoom ' -Prefix
        if ($zoom.Current.Name -ne $savedZoom) { $zoom }
    } 'Fit to reset authoring zoom after saving'
    $expectedRestoreZoom = $fitted.Current.Name
    Write-Host "Authoring view after Fit $expectedRestoreZoom"
    Stop-TestWindow

    # PowerShell parses the actual CSV emitted by the application, including the comma in the source name.
    $records = @(Import-Csv -LiteralPath $csv -Encoding utf8)
    if ($records.Count -ne 1) { throw "Expected 1 CSV record, received $($records.Count)" }
    $expectedCsv = [ordered]@{
        source_path = $source
        image_name = 'reference, calibrated.tif'
        plane = 'XY'
        width = '5'
        height = '4'
        x0 = '1'
        y0 = '1'
        x1 = '4'
        y1 = '3'
        count = '6'
        sum = '59577'
        mean = '9929.5'
        intensity_unit = 'source intensity units'
        source_sha256 = $planeHash
    }
    Assert-Fields $records[0] $expectedCsv
    if ($records[0].software_version -notmatch '^\d+\.\d+\.\d+') { throw 'CSV software version is absent or invalid' }
    $expectedHeader = (@($expectedCsv.Keys) + 'software_version') -join ','
    if (($records[0].PSObject.Properties.Name -join ',') -cne $expectedHeader) { throw 'CSV header differs from the v1 export' }
    Write-Host "PASS Independent CSV readback 6 / 59577 / 9929.5 and plane SHA-256 $planeHash"

    $saved = Get-Content -LiteralPath $session -Raw | ConvertFrom-Json
    Assert-Fields $saved @{ version = 1; software_version = $records[0].software_version; plane = 'XY'; black = $black; white = $white }
    Assert-Fields $saved.source @{ path = $source; width = 5; height = 4; sha256 = $planeHash }
    Assert-Fields $saved.roi @{ x0 = 1; y0 = 1; x1 = 4; y1 = 3 }

    [IO.File]::WriteAllText($malformedSession, '{ "version": ')
    $saved.version = 0
    $saved | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $oldSession -Encoding utf8
    $saved.version = 1
    $saved.source.path = $missingSource
    $saved | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $missingSession -Encoding utf8
    $saved.source.path = $changedSource
    $saved | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $changedSession -Encoding utf8
    # Alter only a scratch input's first sample, preserving the same valid TIFF geometry and layout.
    $changedPixels = [IO.File]::ReadAllBytes($source)
    $changedPixels[158] = 1
    [IO.File]::WriteAllBytes($changedSource, $changedPixels)

    $process = Start-Process -FilePath $exe -ArgumentList '--legacy' -WindowStyle Hidden -PassThru
    $window = Find-Window 'ImageJRS'
    if ($process.Id -eq $writerPid) { throw 'The restore process reused the authoring PID' }
    Write-Host "Production restore process $($process.Id), DPI $([ImageJrsSmoke]::GetDpiForWindow($window))"
    Use-Path 'Session path' $session 'Open Session'
    $null = Wait-Label "Opened session $session"
    Assert-RestoredRoi
    $null = Wait-Label $expectedRestoreZoom
    Write-Host 'PASS Cross-process production restore of the source, ROI, measurements, contrast and fitted view'

    Assert-SessionError $malformedSession 'Invalid session JSON'
    Assert-SessionError $oldSession 'Unsupported session version 0'
    Assert-SessionError $missingSession 'Cannot read source TIFF'
    Assert-SessionError $changedSession 'has changed'

    Use-Path 'CSV path' $source 'Export CSV'
    $null = Wait-Label "Could not export ROI CSV $source. TIFF paths are read-only." -Prefix
    Use-Path 'Session path' $other 'Save Session'
    $null = Wait-Label "Could not save session $other. TIFF paths are read-only." -Prefix
    $unwritable = Join-Path $files 'absent-directory/blocked.csv'
    Use-Path 'CSV path' $unwritable 'Export CSV'
    $null = Wait-Label "Could not export ROI CSV $unwritable. Cannot create temporary output" -Prefix
    if (Test-Path -LiteralPath $unwritable) { throw 'A failed write created the output file' }

    # Prevent replacement of an existing export and check that its contents survive the failure.
    $csvHash = (Get-FileHash -LiteralPath $csv -Algorithm SHA256).Hash
    $lock = [IO.File]::Open($csv, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        Use-Path 'CSV path' $csv 'Export CSV'
        $null = Wait-Label "Could not export ROI CSV $csv. Cannot replace" -Prefix
        if ((Get-FileHash -LiteralPath $csv -Algorithm SHA256).Hash -ne $csvHash) {
            throw 'A refused replacement altered the previous CSV'
        }
    } finally {
        $lock.Dispose()
    }
    Use-Path 'CSV path' $csv 'Export CSV'
    $null = Wait-Label "Exported ROI CSV $csv"
    if ((Get-FileHash -LiteralPath $csv -Algorithm SHA256).Hash -ne $csvHash) {
        throw 'The retried export differs from the original CSV'
    }
    Assert-RestoredRoi
    Use-Path 'Session path' $session 'Open Session'
    $null = Wait-Label "Opened session $session"
    $null = Wait-For { -not (Find-Element 'Could not ' -Prefix) } 'restore error to clear'
    Assert-RestoredRoi
    Write-Host 'PASS Corrupt JSON, old version, absent and changed sources, write failure, source destination protection and recovery'

    Use-Path 'TIFF path' $other 'Open'
    $otherLabel = 'other.TIFF  •  X 5 × Y 4  •  u16'
    $null = Wait-Label $otherLabel -Prefix
    $null = Wait-Label 'No rectangle selected'
    Assert-Levels 0 65535
    Use-Path 'Session path' $emptySession 'Save Session'
    $null = Wait-Label "Saved session $emptySession"
    $empty = Get-Content -LiteralPath $emptySession -Raw | ConvertFrom-Json
    if ($null -eq $empty.PSObject.Properties['roi'] -or $null -ne $empty.roi) { throw 'Empty session did not serialize an explicit null ROI' }
    Use-Path 'Session path' $session 'Open Session'
    $null = Wait-Label "Opened session $session"
    Assert-RestoredRoi
    Use-Path 'Session path' $emptySession 'Open Session'
    $null = Wait-Label "Opened session $emptySession"
    $null = Wait-Label $otherLabel -Prefix
    $null = Wait-Label 'No rectangle selected'
    $null = Wait-For { -not (Find-Element 'Rectangle selection') } 'restored empty ROI outline to clear'
    Assert-Levels 0 65535
    Stop-TestWindow

    foreach ($file in $fixturePath, $source, $other) {
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $fixtureHash) {
            throw "An input TIFF changed unexpectedly: $file"
        }
    }
    Write-Host "PASS No-ROI session round trip and unchanged input TIFF SHA-256 $fixtureHash"
} finally {
    if ($process -and -not $process.HasExited) { Stop-Process -Id $process.Id }
    $null = [ImageJrsSmoke]::SetThreadDpiAwarenessContext($oldDpi)
    $scratch = (Resolve-Path -LiteralPath $files).Path
    $temp = [IO.Path]::GetTempPath()
    if ($scratch.StartsWith($temp, [StringComparison]::OrdinalIgnoreCase) -and
        (Split-Path -Leaf $scratch) -like 'imagejrs-m3-smoke-*') {
        Remove-Item -LiteralPath $scratch -Recurse
    }
}
