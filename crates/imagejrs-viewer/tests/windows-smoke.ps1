# Run with PowerShell 7 from the repository root after building imagejrs-viewer.
param(
    [string]$Viewer = 'target/debug/imagejrs-viewer.exe',
    [string]$Harness = 'target/debug/examples/window_smoke.exe',
    [string]$Fixture = 'testdata/calibration-slide-16bit.tif',
    [switch]$HelpersOnly
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class ImageJrsSmoke {
    private delegate bool WindowCallback(IntPtr window, IntPtr data);
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X, Y; }

    [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32")] public static extern bool ScreenToClient(IntPtr window, ref Point point);
    [DllImport("user32")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32", EntryPoint="GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr window, int index);
    [DllImport("user32", EntryPoint="SetWindowLongPtrW")] public static extern IntPtr SetWindowLongPtr(IntPtr window, int index, IntPtr value);
    [DllImport("user32", SetLastError=true)] public static extern bool PostMessage(IntPtr window, uint msg, IntPtr wp, IntPtr lp);

    [DllImport("user32")] private static extern bool EnumWindows(WindowCallback callback, IntPtr data);
    [DllImport("user32", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder title, int capacity);

    public static IntPtr FindViewer(uint pid, string title) {
        IntPtr result = IntPtr.Zero;
        var text = new StringBuilder(title.Length + 2);
        EnumWindows((window, _) => {
            uint owner; GetWindowThreadProcessId(window, out owner);
            if (owner != pid || !IsWindowVisible(window)) return true;
            GetWindowText(window, text, text.Capacity);
            if (text.ToString() != title) return true;
            result = window;
            return false;
        }, IntPtr.Zero);
        return result;
    }
}
'@

function Wait-For([scriptblock]$Check, [string]$What) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $result = & $Check
        if ($result) { return $result }
        Start-Sleep -Milliseconds 30
    } while ($timer.ElapsedMilliseconds -lt 8000)
    throw "Timed out waiting for $What"
}

function Assert-Pid {
    $owner = 0u
    $null = [ImageJrsSmoke]::GetWindowThreadProcessId($window, [ref]$owner)
    if ($owner -ne $process.Id) { throw 'Test window PID changed' }
}

function Assert-Background {
    Assert-Pid
    if ([ImageJrsSmoke]::GetForegroundWindow() -eq $window) { throw 'The test window became foreground' }
}

function Find-Element([string]$Name, [switch]$Prefix) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $descendants = [System.Windows.Automation.TreeScope]::Descendants
    if ($Prefix) {
        $all = $root.FindAll($descendants, [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($element in $all) {
            if (([string]$element.Current.Name).StartsWith($Name, [StringComparison]::Ordinal)) { return $element }
        }
        return
    }
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $root.FindFirst($descendants, $condition)
}

function Wait-Label([string]$Name, [switch]$Prefix) {
    $element = Wait-For { Find-Element $Name -Prefix:$Prefix } $Name
    Write-Host $element.Current.Name
    return $element
}

function Invoke-Button([string]$Name) {
    Assert-Pid
    $button = Wait-For { Find-Element $Name } $Name
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Set-FilePath([string]$Path) {
    Assert-Pid
    $patternId = [System.Windows.Automation.ValuePattern]::Pattern
    $edit = Wait-For {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::Edit)
        $edit = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        if ($edit) { $edit }
    } 'TIFF path text field'
    $edit.GetCurrentPattern($patternId).SetValue($Path)
    $null = Wait-For { $edit.GetCurrentPattern($patternId).Current.Value -eq $Path } $Path
}

function Open-File([string]$Path) {
    Set-FilePath $Path
    Invoke-Button 'Open'
}

function Send-Input([string]$Action, [ImageJrsSmoke+Point]$Point, [double]$Delta = 0) {
    Assert-Background
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $command = [string]::Format($invariant, '{0} {1} {2} {3}', $Action, ($Point.X / $scale), ($Point.Y / $scale), $Delta)
    [IO.File]::WriteAllText($staging, $command)
    [IO.File]::Move($staging, $inputFile)
    $null = Wait-For { -not [IO.File]::Exists($inputFile) } "example to consume $Action"
    Start-Sleep -Milliseconds 65
}

function Image-Point([double]$XFraction, [double]$YFraction) {
    $image = Wait-For { Find-Element 'TIFF image' } 'TIFF image'
    $rect = $image.Current.BoundingRectangle
    $point = [ImageJrsSmoke+Point]::new()
    $point.X = [int]($rect.Left + $rect.Width * $XFraction)
    $point.Y = [int]($rect.Top + $rect.Height * $YFraction)
    return $point
}

function Client-Point([ImageJrsSmoke+Point]$ScreenPoint) {
    if (-not [ImageJrsSmoke]::ScreenToClient($window, [ref]$ScreenPoint)) { throw 'ScreenToClient failed' }
    return $ScreenPoint
}

function Probe([ImageJrsSmoke+Point]$Point, [string]$Expected) {
    Send-Input move $Point
    $null = Wait-Label $Expected
}

function Click-Pointer([ImageJrsSmoke+Point]$Point) {
    Send-Input down $Point
    Send-Input up $Point
}

function Select-CanvasTool([string]$Tool, [string]$ExpectedHint) {
    $button = Wait-For { Find-Element $Tool } $Tool
    $rect = $button.Current.BoundingRectangle
    $point = [ImageJrsSmoke+Point]::new()
    $point.X = [int]($rect.Left + $rect.Width / 2)
    $point.Y = [int]($rect.Top + $rect.Height / 2)
    Click-Pointer (Client-Point $point)
    $null = Wait-Label $ExpectedHint
}

function Drag-Pointer([ImageJrsSmoke+Point]$Start, [ImageJrsSmoke+Point]$End) {
    Send-Input down $Start
    Send-Input move $End
    Send-Input up $End
}

function Find-Window([string]$Title) {
    Wait-For {
        if ($process.HasExited) { throw "Viewer exited with code $($process.ExitCode)" }
        $found = [ImageJrsSmoke]::FindViewer($process.Id, $Title)
        if ($found -ne [IntPtr]::Zero) { $found }
    } $Title
}

function Stop-TestWindow {
    Assert-Pid
    $null = [ImageJrsSmoke]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    if (-not $process.WaitForExit(2500)) { throw 'Test window did not close normally' }
    if ($process.ExitCode -ne 0) { throw "Viewer exited with code $($process.ExitCode)" }
}

if ($HelpersOnly) { return }

$exe = (Resolve-Path $Viewer).Path
$harnessExe = (Resolve-Path $Harness).Path
$fixturePath = (Resolve-Path $Fixture).Path
$files = Join-Path ([IO.Path]::GetTempPath()) ("imagejrs-viewer-smoke-" + [guid]::NewGuid())
New-Item -ItemType Directory $files | Out-Null
$valid = Join-Path $files 'valid-first.tif'
$corrupt = Join-Path $files 'truncated.tif'
$reopened = Join-Path $files 'valid-reopened.tif'
$loading = Join-Path $files 'loading.tif'
$inputFile = Join-Path $files 'input.txt'
$staging = Join-Path $files 'input.tmp'
$gate = [IO.Path]::ChangeExtension($loading, 'release')
$wide = Join-Path $files 'wide.tif'
$bytes = [IO.File]::ReadAllBytes($fixturePath)
[IO.File]::WriteAllBytes($valid, $bytes)
[IO.File]::WriteAllBytes($corrupt, $bytes[0..189])
[IO.File]::WriteAllBytes($reopened, $bytes)
[IO.File]::WriteAllBytes($loading, $bytes)

# Build a legal, single-row TIFF from the fixture's own IFD.
$wideBytes = [byte[]]::new(158 + 32768 * 2)
[Array]::Copy($bytes, $wideBytes, 158)
$ifdCount = [BitConverter]::ToUInt16($bytes, 8)
for ($index = 0; $index -lt $ifdCount; $index++) {
    $offset = 10 + $index * 12
    $tag = [BitConverter]::ToUInt16($wideBytes, $offset)
    $updated = switch ($tag) { 256 { 32768 } 257 { 1 } 278 { 1 } 279 { 65536 } }
    if ($null -ne $updated) { [BitConverter]::GetBytes([uint32]$updated).CopyTo($wideBytes, $offset + 8) }
}
for ($x = 16384; $x -lt 32768; $x++) {
    $wideBytes[158 + $x * 2] = 0x31
    $wideBytes[159 + $x * 2] = 0xD4
}
[IO.File]::WriteAllBytes($wide, $wideBytes)

$oldDpi = [ImageJrsSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
$window = [IntPtr]::Zero
try {
    $process = Start-Process -FilePath $exe -ArgumentList '--legacy' -WindowStyle Hidden -PassThru
    $window = Find-Window 'ImageJRS'
    Open-File $valid
    $null = Wait-Label 'valid-first.tif  •  X 5 × Y 4  •  u16  •  Physical spacing unknown'
    Open-File $corrupt
    $null = Wait-Label "Could not open $corrupt. Corrupt TIFF" -Prefix
    $null = Wait-Label 'valid-first.tif  •  X 5 × Y 4' -Prefix
    Open-File $reopened
    $null = Wait-Label 'valid-reopened.tif  •  X 5 × Y 4' -Prefix
    $null = Wait-For { -not (Find-Element 'Could not open ' -Prefix) } 'error to clear'
    Open-File $wide
    $null = Wait-Label 'wide.tif  •  X 32768 × Y 1' -Prefix
    Stop-TestWindow

    $window = [IntPtr]::Zero
    $process = Start-Process -FilePath $exe -ArgumentList ('--legacy "{0}"' -f $fixturePath) -WindowStyle Hidden -PassThru
    $window = Find-Window 'ImageJRS'
    $null = Wait-Label 'calibration-slide-16bit.tif  •  X 5 × Y 4' -Prefix
    Stop-TestWindow
    Write-Host 'PASS Production executable path field, CLI path, corrupt-file recovery and wide plane'

    $window = [IntPtr]::Zero
    $process = Start-Process -FilePath $harnessExe -ArgumentList ('"{0}" "{1}"' -f $inputFile, $valid) -WindowStyle Hidden -PassThru
    $window = Find-Window 'ImageJRS Smoke'
    Assert-Pid
    $exStyle = [ImageJrsSmoke]::GetWindowLongPtr($window, -20).ToInt64()
    $null = [ImageJrsSmoke]::SetWindowLongPtr($window, -20, [IntPtr]($exStyle -bor 0x08000000))
    $dpi = [ImageJrsSmoke]::GetDpiForWindow($window)
    $scale = $dpi / 96.0
    Write-Host "Native test window PID $($process.Id), DPI $dpi"

    $null = Wait-Label 'valid-first.tif  •  X 5 × Y 4' -Prefix
    $referenceRoi = 'ROI [1, 4) × [1, 3) · Count 6 · Sum 59577 · Mean 9929.5 (source intensity units)'
    $emptyRoi = 'No rectangle selected'
    $null = Wait-Label $emptyRoi
    $expected = 'Source pixel (3, 2) = 32773'
    Select-CanvasTool 'Rectangle ROI' 'Drag to select · scroll to zoom'
    $edge = Client-Point (Image-Point 0.9 0.875)
    Click-Pointer $edge
    $null = Wait-Label 'ROI [4, 5) × [3, 4) · Count 1 · Sum 12345 · Mean 12345 (source intensity units)'

    $first = Client-Point (Image-Point 0.3 0.375)
    $client = Client-Point (Image-Point 0.7 0.625)
    Drag-Pointer $first $client
    $null = Wait-Label $referenceRoi
    $null = Wait-Label 'Rectangle selection'
    Probe $client $expected

    Select-CanvasTool 'Pan' 'Drag to pan · scroll to zoom'
    $before = (Wait-Label 'Zoom ' -Prefix).Current.Name
    Send-Input wheel $client 1
    $null = Wait-For {
        $label = Find-Element 'Zoom ' -Prefix
        if ($label -and $label.Current.Name -ne $before) { $label }
    } 'zoom to change'
    $zoomed = (Wait-Label 'Zoom ' -Prefix).Current.Name
    Probe $client $expected
    $null = Wait-Label $referenceRoi

    $startDrag = $client
    $startDrag.X += [int](10 * $scale)
    $startDrag.Y += [int](10 * $scale)
    $moved = $client
    $moved.X -= [int](100 * $scale)
    $moved.Y -= [int](60 * $scale)
    Send-Input down $client
    Send-Input move $startDrag
    Send-Input move $moved
    Send-Input up $moved
    Probe $moved $expected
    Send-Input move $client
    $old = (Wait-Label 'Source pixel ' -Prefix).Current.Name
    if ($old -eq $expected) { throw 'Pan did not move the source coordinate' }
    Write-Host "Original screen point after pan reported $old"
    Probe $moved $expected
    $null = Wait-Label $referenceRoi

    $white = Wait-For { Find-Element 'White' } 'White slider'
    $range = $white.GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern)
    $rect = $white.Current.BoundingRectangle
    $sliderPosition = [ImageJrsSmoke+Point]::new()
    $sliderPosition.X = [int]($rect.Left + $rect.Width * 0.4)
    $sliderPosition.Y = [int]($rect.Top + $rect.Height * 0.5)
    $slider = Client-Point $sliderPosition
    Send-Input down $slider
    Send-Input up $slider
    $null = Wait-For { $range.Current.Value -lt 32773 } 'white point below the source sample'
    Write-Host "White level $($range.Current.Value)"
    Probe $moved $expected
    $null = Wait-Label $referenceRoi

    # The remembered source pixel is still (3, 2). Recover (1, 1) from the reported zoom, even if the image is clipped.
    $zoomPercent = [double]::Parse($zoomed.Substring(5).TrimEnd('%'), [Globalization.CultureInfo]::InvariantCulture)
    $samplePitch = $zoomPercent * $scale / 100
    $transformedFirst = $moved
    $transformedFirst.X -= [int](2 * $samplePitch)
    $transformedFirst.Y -= [int]$samplePitch
    Select-CanvasTool 'Rectangle ROI' 'Drag to select · scroll to zoom'
    Click-Pointer $moved
    $null = Wait-Label 'ROI [3, 4) × [2, 3) · Count 1 · Sum 32773 · Mean 32773 (source intensity units)'
    Probe $transformedFirst 'Source pixel (1, 1) = 300'
    Drag-Pointer $moved $transformedFirst
    $null = Wait-Label $referenceRoi
    $null = Wait-Label 'Rectangle selection'
    Write-Host 'PASS Rectangular ROI, reverse drag after zoom/pan/contrast, and single-pixel edge selection'

    Assert-Background
    Open-File $corrupt
    $null = Wait-Label "Could not open $corrupt. Corrupt TIFF" -Prefix
    $null = Wait-Label 'valid-first.tif  •  X 5 × Y 4' -Prefix
    $null = Wait-Label $referenceRoi
    $null = Wait-Label 'Rectangle selection'

    Open-File $loading
    $null = Wait-Label 'Loading ' -Prefix
    $null = Wait-Label $referenceRoi
    Set-FilePath $reopened
    $null = Wait-Label 'Loading ' -Prefix
    Write-Host 'Path changed while loading the previous request'
    [IO.File]::WriteAllText($gate, 'continue')
    $null = Wait-Label 'loading.tif  •  X 5 × Y 4' -Prefix
    $null = Wait-Label $emptyRoi
    $null = Wait-For { -not (Find-Element 'Rectangle selection') } 'rectangle outline to clear'
    Write-Host 'PASS Rectangle retained on failed and pending opens and cleared on successful replacement'

    Stop-TestWindow
    Write-Host 'PASS Native window with egui input harness, zoom, pan, contrast, and loading overlap'
} finally {
    if ($process -and -not $process.HasExited) { Stop-Process -Id $process.Id }
    $null = [ImageJrsSmoke]::SetThreadDpiAwarenessContext($oldDpi)
    foreach ($file in $valid, $corrupt, $reopened, $loading, $wide, $inputFile, $staging, $gate) {
        if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file }
    }
    Remove-Item -LiteralPath $files
}
