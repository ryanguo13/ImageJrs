# Run in the Windows interactive desktop used for the Fiji comparison.
param(
    [string]$Viewer = 'target/release/imagejrs-viewer.exe',
    [string]$Inputs = 'target/fiji-r0/inputs',
    [string]$Output = 'target/fiji-r1/smoke',
    [switch]$Stack,
    [switch]$Performance,
    [switch]$Particles,
    [switch]$ParticleStack,
    [switch]$Commands,
    [switch]$Analysis,
    [switch]$Hyperstack,
    [switch]$Transforms,
    [switch]$DesktopTiming,
    [switch]$WheelReplay,
    [string]$FijiDesktop
)

. "$PSScriptRoot/windows-smoke.ps1" -HelpersOnly -Viewer $Viewer
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;

public static class R1Windows {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32")] private static extern uint SendInput(uint count, Input[] inputs, int size);
    [StructLayout(LayoutKind.Sequential)]
    private struct Input { public uint Type; public InputData Data; }
    [StructLayout(LayoutKind.Explicit, Size=32)]
    private struct InputData {
        [FieldOffset(0)] public ushort Key;
        [FieldOffset(2)] public ushort Scan;
        [FieldOffset(4)] public uint Flags;
        [FieldOffset(24)] public IntPtr Alignment;
    }
    public static void Type(string text) {
        var inputs = new Input[text.Length * 2];
        for (int i = 0; i < text.Length; i++) {
            inputs[2*i] = new Input { Type = 1, Data = new InputData { Scan = text[i], Flags = 4 } };
            inputs[2*i+1] = new Input { Type = 1, Data = new InputData { Scan = text[i], Flags = 6 } };
        }
        if (SendInput((uint) inputs.Length, inputs, Marshal.SizeOf<Input>()) != inputs.Length) {
            throw new InvalidOperationException("SendInput did not insert every character");
        }
    }
    [DllImport("user32")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32")] public static extern bool GetCursorPos(out ImagePoint point);
    [DllImport("user32")] public static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32")] public static extern bool ClientToScreen(IntPtr window, ref ImagePoint point);
    [StructLayout(LayoutKind.Sequential)]
    public struct ImagePoint { public int X, Y; }
    [DllImport("user32")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("dwmapi")] public static extern int DwmGetWindowAttribute(IntPtr window, uint attribute, out Rect bounds, int size);
}
'@

$viewport = [ImageJrsSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
$previousCursor = [R1Windows+ImagePoint]::new()
$null = [R1Windows]::GetCursorPos([ref] $previousCursor)
$Output = (New-Item -ItemType Directory -Path $Output -Force).FullName
$Inputs = (Resolve-Path -LiteralPath $Inputs).Path
$destination = Join-Path $Output 'Results.csv'
if (Test-Path -LiteralPath $destination) { Remove-Item -LiteralPath $destination }
$firstName = 'calibration-slide-16bit.tif'
$secondName = 't1-head-slice065-u16.tif'
$automation = [System.Windows.Automation.AutomationElement]
$start = [Diagnostics.Stopwatch]::StartNew()
$process = if ($FijiDesktop) {
    $launcher = (Resolve-Path -LiteralPath $FijiDesktop).Path
    Start-Process -FilePath $launcher -WorkingDirectory (Split-Path -Parent $launcher) -PassThru -ArgumentList @(
        '--jaunch-skip-console-check', '--allow-multiple', '-Dimagej.updater.disableAutocheck=true', '-Xmx4g', '--'
    )
} else {
    Start-Process -FilePath (Resolve-Path -LiteralPath $Viewer).Path -PassThru
}

function Window([string]$Title) {
    try {
        Wait-For {
            $handle = [ImageJrsSmoke]::FindViewer([uint32] $process.Id, $Title)
            if ($handle -ne [IntPtr]::Zero) { $handle }
        } "window '$Title'"
    } catch {
        $foreground = $automation::FromHandle([ImageJrsSmoke]::GetForegroundWindow()).Current.Name
        throw "$($_.Exception.Message). Foreground window '$foreground'"
    }
}

function Focus([IntPtr]$Target) {
    if ([ImageJrsSmoke]::GetForegroundWindow() -ne $Target) {
        if (![R1Windows]::SetForegroundWindow($Target)) {
            [R1Windows]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
            [R1Windows]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
            $null = [R1Windows]::SetForegroundWindow($Target)
        }
        $name = $automation::FromHandle($Target).Current.Name
        $null = Wait-For { [ImageJrsSmoke]::GetForegroundWindow() -eq $Target } "foreground '$name'"
    }
    Start-Sleep -Milliseconds 150
}

function Find-Control([IntPtr]$Target, [string]$Name) {
    $root = $automation::FromHandle($Target)
    $filter = [System.Windows.Automation.PropertyCondition]::new($automation::NameProperty, $Name)
    $scope = [System.Windows.Automation.TreeScope]::Descendants
    $item = $root.FindFirst($scope, $filter)
    if ($item) { return $item }
    foreach ($child in $root.FindAll($scope, [System.Windows.Automation.Condition]::TrueCondition)) {
        if ($child.Current.Name.StartsWith("$Name ", [StringComparison]::Ordinal)) { return $child }
    }
}

function Click-Control([IntPtr]$Target, [string]$Name) {
    try {
        $control = Wait-For { Find-Control $Target $Name } "control '$Name'"
    } catch {
        $root = $automation::FromHandle($Target)
        $names = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name } | Where-Object { $_ }
        throw "$($_.Exception.Message). Available controls: $($names -join ', ')"
    }
    $bounds = $control.Current.BoundingRectangle
    Write-Verbose "$Name at $bounds"
    Click ([int]($bounds.Left + $bounds.Width / 2)) ([int]($bounds.Top + $bounds.Height / 2))
}

function Click([int]$X, [int]$Y) {
    $null = [R1Windows]::SetCursorPos($X, $Y)
    Start-Sleep -Milliseconds 35
    [R1Windows]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    [R1Windows]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 160
}

function Keys([string]$InputKeys) {
    [Windows.Forms.SendKeys]::SendWait($InputKeys)
    Start-Sleep -Milliseconds 150
}

function Press-Key([byte]$Key) {
    [R1Windows]::keybd_event($Key, 0, 0, [UIntPtr]::Zero)
    [R1Windows]::keybd_event($Key, 0, 2, [UIntPtr]::Zero)
}

function Replace-Number([IntPtr]$Target, [double]$X, [double]$Y, [string]$Value) {
    Click-InClient $Target $X $Y
    [R1Windows]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    Press-Key 0x41
    [R1Windows]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
    [R1Windows]::Type($Value)
    Press-Key 0x0D
    Start-Sleep -Milliseconds 130
}

function Choose-Menu([IntPtr]$Target, [string[]]$Labels) {
    Focus $Target
    foreach ($label in $Labels) { Click-Control $Target $label }
}

function Screen-Signature([int]$X, [int]$Y) {
    $side = 96
    $image = [Drawing.Bitmap]::new($side, $side)
    $graphics = [Drawing.Graphics]::FromImage($image)
    try {
        $graphics.CopyFromScreen($X, $Y, 0, 0, [Drawing.Size]::new($side, $side))
        $pixels = $image.LockBits(
            [Drawing.Rectangle]::new(0, 0, $side, $side),
            [Drawing.Imaging.ImageLockMode]::ReadOnly,
            [Drawing.Imaging.PixelFormat]::Format32bppArgb
        )
        try {
            $bytes = [byte[]]::new($side * [Math]::Abs($pixels.Stride))
            [Runtime.InteropServices.Marshal]::Copy($pixels.Scan0, $bytes, 0, $bytes.Length)
            $sha = [Security.Cryptography.SHA256]::Create()
            try {
                [BitConverter]::ToString($sha.ComputeHash($bytes)) -replace '-', ''
            } finally {
                $sha.Dispose()
            }
        } finally {
            $image.UnlockBits($pixels)
        }
    } finally {
        $graphics.Dispose()
        $image.Dispose()
    }
}

function Watch-Pixels([int]$X, [int]$Y, [scriptblock]$Change) {
    $before = Screen-Signature $X $Y
    $clock = [Diagnostics.Stopwatch]::StartNew()
    & $Change
    do {
        if ((Screen-Signature $X $Y) -ne $before) { return $clock.Elapsed.TotalMilliseconds }
        Start-Sleep -Milliseconds 1
    } while ($clock.ElapsedMilliseconds -lt 1500)
    throw "Canvas pixels did not change at ($X,$Y)"
}

function Give-DialogPath([string]$Title, [string]$Path, [Diagnostics.Stopwatch]$OpenClock) {
    $dialog = Window $Title
    Focus $dialog
    $frame = [R1Windows+Rect]::new()
    if ([R1Windows]::DwmGetWindowAttribute($dialog, 9, [ref] $frame, 16) -ne 0) {
        throw 'Cannot locate the native picker'
    }
    $scale = [ImageJrsSmoke]::GetDpiForWindow($dialog) / 96.0
    if ($FijiDesktop) {
        # AWT's Windows file picker gives its filename field the initial focus.
        Start-Sleep -Milliseconds 150
    } else {
        Click ([int]($frame.Left + ($frame.Right - $frame.Left) * 0.38)) ([int]($frame.Bottom - 60 * $scale))
    }
    [R1Windows]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    [R1Windows]::keybd_event(0x41, 0, 0, [UIntPtr]::Zero)
    [R1Windows]::keybd_event(0x41, 0, 2, [UIntPtr]::Zero)
    [R1Windows]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
    [R1Windows]::Type($Path)
    Start-Sleep -Milliseconds 180
    if ($OpenClock) { $OpenClock.Restart() }
    [R1Windows]::keybd_event(0x0D, 0, 0, [UIntPtr]::Zero)
    [R1Windows]::keybd_event(0x0D, 0, 2, [UIntPtr]::Zero)
    $null = Wait-For { [ImageJrsSmoke]::FindViewer([uint32] $process.Id, $Title) -eq [IntPtr]::Zero } "$Title to close"
}

function Draw-Roi([IntPtr]$Target, [int]$Width, [int]$Height, [int]$X, [int]$Y, [int]$W, [int]$H, [int]$NavigationHeight = 0) {
    Focus $Target
    $client = [R1Windows+Rect]::new()
    $point = [R1Windows+ImagePoint]::new()
    if (![R1Windows]::GetClientRect($Target, [ref] $client) -or ![R1Windows]::ClientToScreen($Target, [ref] $point)) {
        throw 'Cannot locate the image canvas'
    }
    # The image is fitted between the two 24-DIP information rows.
    $dpi = [ImageJrsSmoke]::GetDpiForWindow($Target) / 96.0
    $canvasHeight = $client.Bottom - $NavigationHeight * $dpi
    $pixelSize = [Math]::Min($client.Right / $Width, ($canvasHeight - 48 * $dpi) / $Height)
    $bounds = [Windows.Rect]::new(
        $point.X + ($client.Right - $Width * $pixelSize) / 2,
        $point.Y + ($canvasHeight - $Height * $pixelSize) / 2,
        $Width * $pixelSize, $Height * $pixelSize)
    $sx = [int]($bounds.Left + ($X + 0.5) * $bounds.Width / $Width)
    $sy = [int]($bounds.Top + ($Y + 0.5) * $bounds.Height / $Height)
    $ex = [int]($bounds.Left + ($X + $W - 0.5) * $bounds.Width / $Width)
    $ey = [int]($bounds.Top + ($Y + $H - 0.5) * $bounds.Height / $Height)
    $null = [R1Windows]::SetCursorPos($sx, $sy)
    Start-Sleep -Milliseconds 40
    [R1Windows]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    $null = [R1Windows]::SetCursorPos($ex, $ey)
    Start-Sleep -Milliseconds 50
    [R1Windows]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 200
}

function Click-InClient([IntPtr]$Target, [double]$X, [double]$Y) {
    $client = [R1Windows+ImagePoint]::new()
    $null = [R1Windows]::ClientToScreen($Target, [ref] $client)
    $dpi = [ImageJrsSmoke]::GetDpiForWindow($Target) / 96.0
    Click ([int]($client.X + $X * $dpi)) ([int]($client.Y + $Y * $dpi))
}

function Capture([string]$Name, [IntPtr[]]$Windows) {
    $parts = @(foreach ($handle in $Windows) {
        Focus $handle
        $frame = [R1Windows+Rect]::new()
        if ([R1Windows]::DwmGetWindowAttribute($handle, 9, [ref] $frame, 16) -ne 0) {
            throw 'Cannot determine window frame bounds'
        }
        $width = $frame.Right - $frame.Left
        $height = $frame.Bottom - $frame.Top
        $bitmap = [Drawing.Bitmap]::new($width, $height)
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try { $graphics.CopyFromScreen($frame.Left, $frame.Top, 0, 0, [Drawing.Size]::new($width, $height)) }
        finally { $graphics.Dispose() }
        [pscustomobject]@{ Left = $frame.Left; Top = $frame.Top; Right = $frame.Right; Bottom = $frame.Bottom; Bitmap = $bitmap }
    })
    $left = ($parts | Measure-Object -Property Left -Minimum).Minimum
    $top = ($parts | Measure-Object -Property Top -Minimum).Minimum
    $right = ($parts | Measure-Object -Property Right -Maximum).Maximum
    $bottom = ($parts | Measure-Object -Property Bottom -Maximum).Maximum
    $combined = [Drawing.Bitmap]::new([int]($right - $left), [int]($bottom - $top))
    $graphics = [Drawing.Graphics]::FromImage($combined)
    try {
        $graphics.Clear([Drawing.Color]::FromArgb(220, 225, 230))
        foreach ($part in $parts) {
            $graphics.DrawImageUnscaled($part.Bitmap, ($part.Left - $left), ($part.Top - $top))
        }
        $combined.Save((Join-Path $Output "$Name.png"), [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $graphics.Dispose()
        $combined.Dispose()
        foreach ($part in $parts) { $part.Bitmap.Dispose() }
    }
}

try {
    $root = Window $(if ($FijiDesktop) { '(Fiji Is Just) ImageJ' } else { 'ImageJRS' })
    $null = if ($WheelReplay) {
        Wait-For {
            $process.Refresh()
            $window = [R1Windows+Rect]::new()
            $process.Responding -and
                [R1Windows]::GetClientRect($root, [ref]$window) -and $window.Right -gt 400
        } 'responsive toolbar'
    } else { Wait-For { Find-Control $root 'File' } 'ready toolbar' }
    $startupMs = $start.Elapsed.TotalMilliseconds
    $process.Refresh()
    $startupPeak = $process.PeakWorkingSet64
    Focus $root
    if (!$DesktopTiming) { Capture '01-toolbar' @($root) }
    @("viewer_startup_ms=$startupMs", "startup_peak_working_set_bytes=$startupPeak") | Set-Content (Join-Path $Output 'timing.txt')

    if ($DesktopTiming) {
        if ($WheelReplay) { Keys '^o' }
        else { Choose-Menu $root @('File', "Open$([char]0x2026)") }
        $open = [Diagnostics.Stopwatch]::new()
        $dialog = if ($FijiDesktop) { 'Choose a file' } else { 'Open' }
        Give-DialogPath $dialog (Join-Path $Inputs 't1-head.tif') $open
        $image = Window 't1-head.tif'
        $open.Stop()
        Focus $image
        $window = [R1Windows+Rect]::new()
        $origin = [R1Windows+ImagePoint]::new()
        $null = [R1Windows]::GetClientRect($image, [ref] $window)
        $null = [R1Windows]::ClientToScreen($image, [ref] $origin)
        if ($WheelReplay) {
            $x = [int]($origin.X + $window.Right * 0.50)
            $y = [int]($origin.Y + $window.Bottom * 0.38)
            $null = [R1Windows]::SetCursorPos($x + 48, $y + 48)
            Start-Sleep -Milliseconds 150
        } else {
            $x = $origin.X + $window.Right - 112
            $y = $origin.Y + $window.Bottom - 96
        }
        $traverse = [Diagnostics.Stopwatch]::StartNew()
        for ($slice = 2; $slice -le 129; $slice++) {
            if ([ImageJrsSmoke]::GetForegroundWindow() -ne $image) {
                throw "Z traversal lost image focus at slice $slice"
            }
            try {
                $null = Watch-Pixels $x $y {
                    if ($WheelReplay) { [R1Windows]::mouse_event(0x0800, 0, 0, [uint32]4294967176, [UIntPtr]::Zero) }
                    else { Press-Key 0xDD }
                }
            }
            catch { throw "Z traversal timed out at slice $slice. $_" }
        }
        $traverse.Stop()
        $process.Refresh()
        [pscustomobject]@{
            startup_ms = $startupMs
            startup_peak_working_set_bytes = $startupPeak
            open_ms = $open.Elapsed.TotalMilliseconds
            traverse_ms = $traverse.Elapsed.TotalMilliseconds
            peak_working_set_bytes = $process.PeakWorkingSet64
        } | Export-Csv -NoTypeInformation (Join-Path $Output 'trial.csv')
        return
    }

    if ($Transforms) {
        Choose-Menu $root @('File', "Open$([char]0x2026)")
        Give-DialogPath 'Open' (Join-Path $Inputs $firstName)
        $image = Window $firstName
        Draw-Roi $image 5 4 1 1 3 2
        Choose-Menu $root @('Image', 'Crop')
        Choose-Menu $root @('Image', 'Transform', 'Rotate 90 Degrees Right')
        $rotated = Join-Path $Output 'desktop-rotated.tif'
        if (Test-Path -LiteralPath $rotated) { Remove-Item -LiteralPath $rotated }
        Choose-Menu $root @('File', 'Save As', "TIFF (current plane)$([char]0x2026)")
        Give-DialogPath 'Save as TIFF' $rotated
        $null = Wait-For { Test-Path -LiteralPath $rotated } 'saved crop and rotation'
        Choose-Menu $root @('Image', 'Type', '32-bit')
        $float = Join-Path $Output 'desktop-f32.tif'
        if (Test-Path -LiteralPath $float) { Remove-Item -LiteralPath $float }
        Choose-Menu $root @('File', 'Save As', "TIFF (current plane)$([char]0x2026)")
        Give-DialogPath 'Save as TIFF' $float
        $null = Wait-For { Test-Path -LiteralPath $float } 'saved 32-bit conversion'
        Choose-Menu $root @('Image', 'Type', '8-bit')
        $png = Join-Path $Output 'desktop-u8.png'
        if (Test-Path -LiteralPath $png) { Remove-Item -LiteralPath $png }
        Choose-Menu $root @('File', 'Save As', "PNG$([char]0x2026)")
        Give-DialogPath 'Save as PNG' $png
        $null = Wait-For { Test-Path -LiteralPath $png } 'saved 8-bit PNG conversion'
        Focus $image
        Keys '^m'
        $results = Window 'Results'
        Capture 'transform-results' @($root, $image, $results)
        'PASS native Crop, Rotate 90 Degrees Right, Type conversion, TIFF and PNG saves'
        return
    }

    if ($Hyperstack) {
        Choose-Menu $root @('File', "Open$([char]0x2026)")
        Give-DialogPath 'Open' (Join-Path $Inputs 'czt.tif')
        $image = Window 'czt.tif'
        Focus $image
        Keys '^m'
        $results = Window 'Results'
        Focus $image
        $size = [R1Windows+Rect]::new()
        $null = [R1Windows]::GetClientRect($image, [ref] $size)
        $dpi = [ImageJrsSmoke]::GetDpiForWindow($image) / 96.0
        $y = $size.Bottom / $dpi - 16
        Click-InClient $image 36 $y
        Keys '^m'
        Click-InClient $image 146 $y
        Keys '^m'
        Click-InClient $image 258 $y
        Keys '^m'
        Choose-Menu $root @('Image', 'Stacks', 'Z Project (Maximum Intensity)')
        $projected = Window 'MAX_czt.tif'
        Focus $projected
        Keys '^m'
        Focus $results
        Click-InClient $results 14 10
        Click-InClient $results 35 34
        Give-DialogPath 'Save Results' $destination
        $null = Wait-For { Test-Path -LiteralPath $destination } 'C/Z/T Results CSV'
        $rows = @(Import-Csv -LiteralPath $destination)
        $means = ($rows.Mean -join ',')
        Capture 'czt-results' @($root, $image, $projected, $results)
        if ($rows.Count -ne 5 -or $means -ne '0,1,11,111,121' -or
            $rows[3].Channel -ne '2' -or $rows[3].Slice -ne '2' -or $rows[3].Frame -ne '2' -or
            $rows[4].Image -ne 'MAX_czt.tif') {
            throw "Unexpected C/Z/T and projection Results: $($rows | ConvertTo-Json -Compress)"
        }
        'PASS native C/Z/T sliders and maximum intensity projection'
        return
    }

    if ($Particles -or $ParticleStack) {
        $source = if ($ParticleStack) { 'two-particles-stack.tif' } else { 'two-particles.tif' }
        Choose-Menu $root @('File', "Open$([char]0x2026)")
        Give-DialogPath 'Open' (Join-Path $Inputs $source)
        $imageWindow = Window $source
        Choose-Menu $root @('Image', 'Adjust', "Threshold$([char]0x2026)")
        $panel = Window 'Threshold'
        Focus $panel
        Replace-Number $panel 30 10 '200'
        Replace-Number $panel 30 33 '220'
        Click-InClient $panel 26 78
        $null = Wait-For { [ImageJrsSmoke]::FindViewer([uint32] $process.Id, 'Threshold') -eq [IntPtr]::Zero } 'Threshold panel closes'
        Choose-Menu $root @('Process', 'Binary', 'Convert to Mask')
        $panel = Window 'Convert to Mask'
        Focus $panel
        if ($ParticleStack) {
            Click-InClient $panel 10 55
            Click-InClient $panel 20 76
        } else { Click-InClient $panel 20 55 }
        $null = Wait-For { [ImageJrsSmoke]::FindViewer([uint32] $process.Id, 'Convert to Mask') -eq [IntPtr]::Zero } 'Convert to Mask panel closes'
        Choose-Menu $root @('Analyze', "Analyze Particles$([char]0x2026)")
        $panel = Window 'Analyze Particles'
        Focus $panel
        if ($ParticleStack) {
            Click-InClient $panel 10 55
            Click-InClient $panel 20 76
        } else { Click-InClient $panel 20 55 }
        $results = Window 'Results'
        Capture 'particles-results' @($root, $imageWindow, $results)
        Focus $results
        Click-InClient $results 14 10
        Click-InClient $results 35 34
        Give-DialogPath 'Save Results' $destination
        $null = Wait-For { Test-Path -LiteralPath $destination } 'particle Results CSV'
        $rows = @(Import-Csv -LiteralPath $destination)
        $expectedAreas = if ($ParticleStack) { '20,39,20,39' } else { '20,39' }
        $expectedCounts = if ($ParticleStack) { '80,156,80,156' } else { '80,156' }
        $expectedSlices = if ($ParticleStack) { '1,1,2,2' } else { '1,1' }
        if (($rows.Area -join ',') -ne $expectedAreas -or
            (($rows | ForEach-Object { $_.Count }) -join ',') -ne $expectedCounts -or
            ($rows.Slice -join ',') -ne $expectedSlices -or ($rows | Where-Object 'Area Unit' -ne 'mm^2')) {
            throw "Unexpected particle Results: $($rows | ConvertTo-Json -Compress)"
        }
        $mask = Join-Path $Output 'desktop-mask.tif'
        if (Test-Path -LiteralPath $mask) { Remove-Item -LiteralPath $mask }
        Choose-Menu $root @('File', 'Save As', "TIFF (current plane)$([char]0x2026)")
        Give-DialogPath 'Save as TIFF' $mask
        $null = Wait-For { Test-Path -LiteralPath $mask } 'saved desktop mask'
        $rows | Format-Table
        'PASS Threshold, Convert to Mask, Analyze Particles, Results CSV and Save As TIFF from native desktop'
        return
    }

    if ($Analysis) {
        $reference = Get-Content -Raw -LiteralPath (Join-Path $Inputs 'fiji-analysis.json') | ConvertFrom-Json
        Choose-Menu $root @('File', "Open$([char]0x2026)")
        Give-DialogPath 'Open' (Join-Path $Inputs 'gray16.tif')
        $image = Window 'gray16.tif'
        Draw-Roi $image 4 3 1 0 3 2
        Keys '^h'
        $histogram = Window 'Histogram'
        $clipboard = [Windows.Forms.Clipboard]::GetDataObject()
        try {
            Focus $histogram
            Capture 'histogram' @($root, $image, $histogram)
            Click-InClient $histogram 42 327
            $table = Get-Clipboard -Raw
            $rows = @($table | ConvertFrom-Csv -Delimiter "`t")
            $expected = $reference.samples.gray16.rectangle
            if ($rows.Count -ne 256) { throw "Expected 256 histogram bins, got $($rows.Count)" }
            for ($bin = 0; $bin -lt $rows.Count; $bin++) {
                if ([int]$rows[$bin].Count -ne $expected.counts[$bin] -or
                    [double]$rows[$bin].Value -ne ($expected.histMin + $bin * $expected.binSize)) {
                    throw "Histogram bin $bin differs from Fiji"
                }
            }
            $table | Set-Content -LiteralPath (Join-Path $Output 'histogram.tsv')
            $null = [ImageJrsSmoke]::PostMessage($histogram, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)

            Draw-Roi $image 4 3 0 0 4 3
            Keys '^k'
            $profile = Window 'Plot Profile'
            Focus $profile
            Capture 'profile' @($root, $image, $profile)
            Click-InClient $profile 42 327
            $table = Get-Clipboard -Raw
            $rows = @($table | ConvertFrom-Csv -Delimiter "`t")
            $expected = $reference.samples.gray16.columns.values
            if ($rows.Count -ne $expected.Count) { throw "Unexpected profile length $($rows.Count)" }
            for ($column = 0; $column -lt $rows.Count; $column++) {
                if ([double]$rows[$column].'Distance (pixels)' -ne $column -or
                    [Math]::Abs([double]$rows[$column].Intensity - $expected[$column]) -gt 1e-10) {
                    throw "Profile column $column differs from Fiji"
                }
            }
            $table | Set-Content -LiteralPath (Join-Path $Output 'profile.tsv')
        } finally {
            if ($null -ne $clipboard) { [Windows.Forms.Clipboard]::SetDataObject($clipboard, $true) }
            else { [Windows.Forms.Clipboard]::Clear() }
        }
        'PASS Histogram and Plot Profile shortcuts with native clipboard values compared against Fiji'
        return
    }

    if ($Commands) {
        Choose-Menu $root @('File', "New$([char]0x2026)")
        $new = Window 'New Image'
        Focus $new
        Click-InClient $new 27 124
        $blank = Window 'Untitled'
        $null = [ImageJrsSmoke]::PostMessage($blank, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        Choose-Menu $root @('File', "Open$([char]0x2026)")
        Give-DialogPath 'Open' (Join-Path $Inputs $firstName)
        $image = Window $firstName
        Draw-Roi $image 5 4 1 1 3 2
        Press-Key 0x54
        $manager = Window 'ROI Manager'
        Choose-Menu $root @('Analyze', "Set Measurements$([char]0x2026)")
        $options = Window 'Set Measurements'
        Focus $options
        Click-InClient $options 25 56
        Click-InClient $options 12 130
        Choose-Menu $root @('Analyze', 'Histogram')
        $histogram = Window 'Histogram'
        $null = [ImageJrsSmoke]::PostMessage($histogram, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        Choose-Menu $root @('Analyze', 'Plot Profile')
        $profile = Window 'Plot Profile'
        $null = [ImageJrsSmoke]::PostMessage($profile, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        Choose-Menu $root @('Image', "Duplicate$([char]0x2026)")
        $copy = Window "$firstName-1"
        Focus $copy
        Keys '^m'
        $results = Window 'Results'
        Focus $image
        Keys '^c'
        Keys '^v'
        Keys '^z'
        Choose-Menu $root @('Image','Transform','Flip Horizontally')
        Focus $image
        Keys '^z'
        Focus $manager
        Click-InClient $manager 50 10
        Focus $image
        Keys '^m'
        Choose-Menu $root @('Analyze', "Set Scale$([char]0x2026)")
        $scalePanel = Window 'Set Scale'
        Focus $scalePanel
        Replace-Number $scalePanel 42 34 '0.5'
        Click-InClient $scalePanel 13 105
        $null = Wait-For { [ImageJrsSmoke]::FindViewer([uint32] $process.Id, 'Set Scale') -eq [IntPtr]::Zero } 'Set Scale panel closes'
        Focus $root
        Click-Control $root 'Straight Line'
        Draw-Roi $image 5 4 1 1 4 3
        Keys '^m'
        Draw-Roi $image 5 4 4 3 -1 1
        Keys '^m'
        Focus $results
        Click-InClient $results 14 10
        Click-InClient $results 35 34
        Give-DialogPath 'Save Results' $destination
        $null = Wait-For { Test-Path -LiteralPath $destination } 'command Results CSV'
        $rows = @(Import-Csv -LiteralPath $destination)
        if ($rows.Count -ne 4 -or $rows[0].Image -ne "$firstName-1" -or
            $rows[1].Image -ne $firstName -or $rows[0].Mean -ne '9929.5' -or $rows[1].Mean -ne '9929.5' -or
            $rows[2].Length -eq '' -or [Math]::Abs([double]$rows[2].Length - [Math]::Sqrt(13) * 0.5) -gt 1e-9 -or
            $rows[3].Length -eq '' -or [Math]::Abs([double]$rows[3].Length - [Math]::Sqrt(5) * 0.5) -gt 1e-9) {
            throw "Unexpected desktop command results: $($rows | ConvertTo-Json -Compress)"
        }
        Capture 'command-results' @($root, $image, $copy, $results)
        'PASS native New, ROI Manager, Histogram, Plot Profile, Duplicate, Copy/Paste, Flip, Undo, Set Scale and calibrated line editing'
        return
    }

    if ($Stack -or $Performance) {
        $source = 't1-head.tif'
        Click-Control $root 'File'
        Click-Control $root "Open$([char]0x2026)"
        $open = [Diagnostics.Stopwatch]::new()
        Give-DialogPath 'Open' (Join-Path $Inputs $source) $open
        $stackWindow = Window $source
        $open.Stop()
        Focus $stackWindow
        for ($slice = 2; $slice -le 65; $slice++) {
            Press-Key 0xDD
            Start-Sleep -Milliseconds 40
        }
        if ($Performance) {
            $process.Refresh()
            $timing = Join-Path $Output 'interaction.csv'
            'scenario,trial,ms' | Set-Content -Encoding utf8 $timing
            Add-Content -Encoding utf8 $timing "open_confirmation_to_window,0,$($open.Elapsed.TotalMilliseconds)"
            "initial_peak_working_set_bytes=$($process.PeakWorkingSet64)" | Add-Content (Join-Path $Output 'timing.txt')
            $point = [R1Windows+ImagePoint]::new()
            $rect = [R1Windows+Rect]::new()
            $null = [R1Windows]::ClientToScreen($stackWindow, [ref] $point)
            $null = [R1Windows]::GetClientRect($stackWindow, [ref] $rect)
            $x = [int]($point.X + $rect.Right * 0.50)
            $y = [int]($point.Y + $rect.Bottom * 0.38)
            $null = [R1Windows]::SetCursorPos($x + 48, $y + 48)
            Start-Sleep -Milliseconds 150
            for ($i = 0; $i -lt 100; $i++) {
                $wheel = if ($i % 2 -eq 0) { [uint32]4294967176 } else { [uint32]120 }
                $zoomKey = if ($i % 2 -eq 0) { 0x6B } else { 0x6D }
                try {
                    $ms = Watch-Pixels $x $y { [R1Windows]::mouse_event(0x0800, 0, 0, $wheel, [UIntPtr]::Zero) }
                }
                catch { throw "Slice trial $i failed. $_" }
                Add-Content -Encoding utf8 $timing "slice,$i,$ms"
                try { $ms = Watch-Pixels $x $y { Press-Key $zoomKey } }
                catch { throw "Zoom trial $i failed. $_" }
                Add-Content -Encoding utf8 $timing "zoom,$i,$ms"
            }
            Keys '+c'
            $contrast = Window 'B&C'
            Focus $contrast
            $point = [R1Windows+ImagePoint]::new()
            $null = [R1Windows]::ClientToScreen($contrast, [ref] $point)
            $scale = [ImageJrsSmoke]::GetDpiForWindow($contrast) / 96.0
            for ($i = 0; $i -lt 100; $i++) {
                $offset = if ($i % 2 -eq 0) { 9 } else { 49 }
                $null = [R1Windows]::SetCursorPos([int]($point.X + $offset * $scale), [int]($point.Y + 27 * $scale))
                Start-Sleep -Milliseconds 100
                try {
                    $ms = Watch-Pixels $x $y {
                        [R1Windows]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
                    }
                } catch {
                    Capture 'contrast-timeout' @($stackWindow, $contrast)
                    throw "Contrast trial $i failed. $_"
                } finally {
                    [R1Windows]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
                }
                Add-Content -Encoding utf8 $timing "contrast,$i,$ms"
                Start-Sleep -Milliseconds 150
            }
            'PASS 100 visible pixel updates for each of slice, zoom and contrast'
            return
        }
        Draw-Roi $stackWindow 256 256 65 91 32 16 26
        Keys '^m'
        $results = Window 'Results'
        Capture '06-stack-results' @($root, $stackWindow, $results)
        Focus $results
        Click-InClient $results 14 10
        Click-InClient $results 35 34
        Give-DialogPath 'Save Results' $destination
        $null = Wait-For { Test-Path -LiteralPath $destination } 'stack Results CSV'
        $row = Import-Csv -LiteralPath $destination
        if ($row.Image -ne $source -or $row.Slice -ne '65' -or $row.Sum -ne '60110' -or $row.Mean -ne '117.40234375' -or
            $row.Count -ne '512' -or $row.'Area Unit' -ne 'mm^2' -or [Math]::Abs([double]$row.Area - 1152.0023040034562) -gt 1e-9) {
            throw "Unexpected T1 stack row: $($row | ConvertTo-Json -Compress)"
        }
        $row | Format-List
        'PASS original T1 stack, bracket key navigation, exact slice-65 ROI and calibrated area'
        return
    }

    Focus $root
    Click-Control $root 'File'
    Click-Control $root "Open$([char]0x2026)"
    Give-DialogPath 'Open' (Join-Path $Inputs $firstName)
    $first = Window $firstName
    Focus $root
    Click-Control $root 'File'
    Click-Control $root "Open$([char]0x2026)"
    Give-DialogPath 'Open' (Join-Path $Inputs $secondName)
    $second = Window $secondName
    if ($first -eq $second) { throw 'Expected two independent native windows' }
    Capture '02-two-images' @($root, $first, $second)

    Focus $root
    Click-Control $root 'Rectangle'
    Draw-Roi $first 5 4 1 1 3 2
    if ([ImageJrsSmoke]::FindViewer([uint32] $process.Id, 'Results') -ne [IntPtr]::Zero) { throw 'Releasing the mouse unexpectedly measured the first ROI' }
    Focus $root
    Click-Control $root 'Analyze'
    Click-Control $root 'Measure'
    $results = Window 'Results'

    Focus $root
    Click-Control $root 'Window'
    Click-Control $root $secondName
    $null = Wait-For { [ImageJrsSmoke]::GetForegroundWindow() -eq $second } 'Window menu activated T1'
    Draw-Roi $second 256 256 65 91 32 16
    Keys '+c'
    $contrast = Window 'B&C'
    Focus $contrast
    Click-InClient $contrast 35 36
    Capture '03-brightness-contrast' @($root, $first, $second, $contrast)
    $null = [ImageJrsSmoke]::PostMessage($contrast, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    Focus $second
    Keys '^m'
    Capture '04-results' @($root, $first, $second, $results)

    Focus $results
    Keys '^a'
    Keys '^c'
    Focus $results
    Click-InClient $results 14 10
    Click-InClient $results 35 34
    Give-DialogPath 'Save Results' $destination
    $null = Wait-For { Test-Path -LiteralPath $destination } 'saved native Results CSV'
    $rows = @(Import-Csv -LiteralPath $destination)
    if ($rows.Count -ne 2 -or $rows[0].Image -ne $firstName -or $rows[1].Image -ne $secondName -or
        $rows[0].Mean -ne '9929.5' -or $rows[1].Mean -ne '117.40234375' -or
        $rows[0].Sum -ne '59577' -or $rows[1].Sum -ne '60110') {
        throw "Unexpected saved rows: $($rows | ConvertTo-Json -Compress)"
    }
    Focus $second
    Keys '^w'
    $null = Wait-For { [ImageJrsSmoke]::FindViewer([uint32] $process.Id, $secondName) -eq [IntPtr]::Zero } 'T1 closes via Ctrl+W'
    $null = Window $firstName
    Focus $first
    Keys '^m'
    Capture '05-repeat-after-close' @($root, $first, $results)
    $rows | Format-Table
    'PASS menu, native dialogs, independent viewports, focus, selection, display, shortcuts and exact two-row CSV'
} finally {
    if (!$process.HasExited) { Stop-Process -Id $process.Id }
    $null = [R1Windows]::SetCursorPos($previousCursor.X, $previousCursor.Y)
    $null = [ImageJrsSmoke]::SetThreadDpiAwarenessContext($viewport)
}
