# Self-contained isolated-desktop (exebox) GUI & OpenGL framebuffer smoke suite for ImageJRS.
param(
    [string]$Binary = 'target/release/examples/desktop_smoke.exe',
    [string]$R0Inputs = 'target/fiji-r0/inputs',
    [string]$R2Fixtures = 'target/fiji-r2/fixtures',
    [string]$Output = 'target/fiji-r3/exebox-smoke',
    [ValidateSet('All', 'Wave2', 'Wave3', 'Wave4', 'Stack', 'Perf')][string]$Suite = 'All'
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -ReferencedAssemblies System.Drawing @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;

public static class ExeboxWindow {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lp);

    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder sb, int cap);

    public static IntPtr FindWindow(uint pid, string title) {
        IntPtr found = IntPtr.Zero;
        var sb = new StringBuilder(title.Length + 32);
        EnumWindows((hwnd, _) => {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner != pid || !IsWindowVisible(hwnd)) return true;
            GetWindowText(hwnd, sb, sb.Capacity);
            if (sb.ToString() == title) {
                found = hwnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static void StitchBmpsToPng(string[] bmpPaths, string destPath) {
        var bmps = new List<Bitmap>();
        try {
            int totalW = 12;
            int maxH = 0;
            foreach (var p in bmpPaths) {
                var bmp = new Bitmap(p);
                bmps.Add(bmp);
                totalW += bmp.Width + 12;
                if (bmp.Height + 24 > maxH) maxH = bmp.Height + 24;
            }
            using (var canvas = new Bitmap(Math.Max(1, totalW), Math.Max(1, maxH)))
            using (var g = Graphics.FromImage(canvas)) {
                g.Clear(Color.FromArgb(224, 228, 232));
                int x = 12;
                foreach (var bmp in bmps) {
                    g.DrawImage(bmp, x, 12, bmp.Width, bmp.Height);
                    x += bmp.Width + 12;
                }
                canvas.Save(destPath, ImageFormat.Png);
            }
        } finally {
            foreach (var bmp in bmps) bmp.Dispose();
        }
    }
}
'@

$Output = (New-Item -ItemType Directory -Path $Output -Force).FullName
$exe = (Resolve-Path -LiteralPath $Binary).Path
$r0 = (Resolve-Path -LiteralPath $R0Inputs).Path
$r2 = (Resolve-Path -LiteralPath $R2Fixtures).Path
$cmdFile = Join-Path $Output 'cmd.txt'
$cmdTmp = Join-Path $Output 'cmd.tmp'
$ackFile = Join-Path $Output 'ack.txt'
foreach ($f in @($cmdFile, $cmdTmp, $ackFile)) {
    if (Test-Path -LiteralPath $f) { Remove-Item -LiteralPath $f -Force }
}

$proc = Start-Process -FilePath $exe -ArgumentList @("`"$cmdFile`"", "`"$ackFile`"") -PassThru
$null = $proc.Handle

function Wait-Until([scriptblock]$Cond, [string]$What, [int]$TimeoutMs = 10000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $val = & $Cond
        if ($val) { return $val }
        if ($proc.HasExited) { throw "desktop_smoke exited early (code $($proc.ExitCode)) while waiting for $What" }
        Start-Sleep -Milliseconds 5
    }
    throw "Timed out after ${TimeoutMs}ms waiting for $What"
}

function Send-Cmd([string]$Command, [int]$TimeoutMs = 15000) {
    if (Test-Path -LiteralPath $ackFile) { Remove-Item -LiteralPath $ackFile -Force }
    [IO.File]::WriteAllText($cmdTmp, $Command, [Text.UTF8Encoding]::new($false))
    [IO.File]::Move($cmdTmp, $cmdFile)
    $reply = Wait-Until {
        if (Test-Path -LiteralPath $ackFile) {
            try { return [IO.File]::ReadAllText($ackFile) } catch { return $null }
        }
    } "ack for '$Command'" $TimeoutMs
    Remove-Item -LiteralPath $ackFile -Force -ErrorAction SilentlyContinue
    if ($reply.StartsWith('ERR ', [StringComparison]::Ordinal)) {
        throw "Command '$Command' failed: $($reply.Substring(4))"
    }
    if (-not $reply.StartsWith('OK ', [StringComparison]::Ordinal)) {
        throw "Unexpected ack format for '$Command': $reply"
    }
    return $reply.Substring(3)
}

function Wait-Hwnd([string]$Title) {
    return Wait-Until {
        $h = [ExeboxWindow]::FindWindow([uint32]$proc.Id, $Title)
        if ($h -ne [IntPtr]::Zero) { $h }
    } "window '$Title'"
}

function Parse-Kv([string]$Text) {
    $map = @{}
    foreach ($part in $Text -split ';') {
        $kv = $part -split '=', 2
        if ($kv.Count -eq 2) { $map[$kv[0]] = $kv[1] }
    }
    return [pscustomobject]@{
        Hash    = $map['hash']
        W       = [int]$map['w']
        H       = [int]$map['h']
        NonBg   = [int]$map['non_bg']
        Gray    = [int]$map['gray']
        Red     = [int]$map['red']
        Green   = [int]$map['green']
        Blue    = [int]$map['blue']
        Cyan    = [int]$map['cyan']
        Magenta = [int]$map['magenta']
        Yellow  = [int]$map['yellow']
        Rg      = [int]$map['rg']
    }
}

function Capture-Viewport([string]$Target, [string]$BmpPath = '') {
    $cmd = if ($BmpPath) { "capture $Target $BmpPath" } else { "capture $Target" }
    return Parse-Kv (Send-Cmd $cmd)
}

function Save-CompositePng([string[]]$Targets, [string]$DestPng) {
    $bmps = @()
    try {
        for ($i = 0; $i -lt $Targets.Count; $i++) {
            $bmp = Join-Path $Output ("_tmp_{0}_{1}.bmp" -f $Targets[$i], $i)
            $cap = Capture-Viewport $Targets[$i] $bmp
            if ($cap.NonBg -le 20) {
                throw "Captured viewport '$($Targets[$i])' rendered no UI/image pixels (non_bg=$($cap.NonBg))"
            }
            $bmps += $bmp
        }
        [ExeboxWindow]::StitchBmpsToPng($bmps, $DestPng)
    } finally {
        foreach ($b in $bmps) {
            if (Test-Path -LiteralPath $b) { Remove-Item -LiteralPath $b -Force -ErrorAction SilentlyContinue }
        }
    }
}

function Measure-Update([string]$Command, [string]$BeforeHash) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $ack = Send-Cmd $Command
    $cap = Capture-Viewport 'active'
    $sw.Stop()
    if ($cap.Hash -eq $BeforeHash) {
        throw "Framebuffer hash did not change after '$Command' (still $BeforeHash)"
    }
    return [pscustomobject]@{ Ms = $sw.Elapsed.TotalMilliseconds; Cap = $cap; Ack = $ack }
}

try {
    # 1. Verify root window UIA controls + real OpenGL framebuffer render.
    $rootHwnd = Wait-Hwnd 'ImageJRS'
    $rootCap = Capture-Viewport 'root'
    if ($rootCap.NonBg -le 100) {
        throw "Root viewport framebuffer appears blank (non_bg=$($rootCap.NonBg))"
    }
    $uia = [System.Windows.Automation.AutomationElement]::FromHandle($rootHwnd)
    $controls = $uia.FindAll(
        [System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition
    ) | ForEach-Object { $_.Current.Name } | Where-Object { $_ }
    foreach ($expectedControl in @('File', 'Edit', 'Image', 'Process', 'Analyze', 'Segmented Line', 'Freehand Line')) {
        if ($controls -notcontains $expectedControl) {
            throw "Missing UIA control '$expectedControl'. Found: $($controls -join ', ')"
        }
    }
    Write-Host "PASS UIA root toolbar + GL render ($($rootCap.W)x$($rootCap.H), non_bg=$($rootCap.NonBg))"

    $runWave2 = $Suite -in @('All', 'Wave2')
    $runWave3 = $Suite -in @('All', 'Wave3')
    $runWave4 = $Suite -in @('All', 'Wave4')
    $runStack = $Suite -in @('All', 'Stack')
    $runPerf = $Suite -in @('All', 'Perf')

    if ($runWave2) {
        # 2A. Hyperstack C/Z/T + Project + 6 LUTs + Composite on czt.tif
        $cztPath = Join-Path $r2 'czt.tif'
        $openedTitle = Send-Cmd "open $cztPath"
        if ($openedTitle -ne 'czt.tif') { throw "Unexpected title '$openedTitle'" }
        $null = Wait-Hwnd 'czt.tif'

        $m0 = Send-Cmd 'measure'
        if ($m0 -notmatch 'mean=0(;|$)') { throw "Expected C1/Z1/T1 mean=0, got: $m0" }
        $null = Send-Cmd 'channel 2'
        $m1 = Send-Cmd 'measure'
        if ($m1 -notmatch 'mean=1(;|$)') { throw "Expected C2/Z1/T1 mean=1, got: $m1" }
        $null = Send-Cmd 'slice 2'
        $m2 = Send-Cmd 'measure'
        if ($m2 -notmatch 'mean=11(;|$)') { throw "Expected C2/Z2/T1 mean=11, got: $m2" }
        $null = Send-Cmd 'frame 2'
        $m3 = Send-Cmd 'measure'
        if ($m3 -notmatch 'mean=111(;|$)') { throw "Expected C2/Z2/T2 mean=111, got: $m3" }

        $projTitle = Send-Cmd 'project'
        if ($projTitle -ne 'MAX_czt.tif') { throw "Expected MAX_czt.tif, got '$projTitle'" }
        $m4 = Send-Cmd 'measure'
        if ($m4 -notmatch 'mean=121(;|$)') { throw "Expected MAX_czt.tif mean=121, got: $m4" }
        $null = Send-Cmd 'close'
        $null = Send-Cmd 'activate czt.tif'

        # Move to C1/Z2/T2 (pixel value 110) so LUTs & Composite render brightly.
        $null = Send-Cmd 'channel 1'
        $null = Send-Cmd 'slice 2'
        $null = Send-Cmd 'frame 2'
        $grayCap = Capture-Viewport 'active'
        if ($grayCap.Gray -le 0 -or $grayCap.Red -ne 0 -or $grayCap.Green -ne 0 -or $grayCap.Blue -ne 0) {
            throw "Expected pure grayscale canvas for Gray LUT, got: $($grayCap | ConvertTo-Json -Compress)"
        }

        $prevHash = $grayCap.Hash
        $lutExpect = @(
            @{ Name = 'fire'; Prop = 'Yellow' },
            @{ Name = 'red'; Prop = 'Red' },
            @{ Name = 'green'; Prop = 'Green' },
            @{ Name = 'blue'; Prop = 'Blue' },
            @{ Name = 'cyan'; Prop = 'Cyan' },
            @{ Name = 'magenta'; Prop = 'Magenta' },
            @{ Name = 'yellow'; Prop = 'Yellow' }
        )
        foreach ($item in $lutExpect) {
            $step = Measure-Update "lut $($item.Name)" $prevHash
            $prevHash = $step.Cap.Hash
            if ($step.Cap.$($item.Prop) -le 0) {
                throw "LUT '$($item.Name)' did not produce expected $($item.Prop) pixels: $($step.Cap | ConvertTo-Json -Compress)"
            }
        }
        $stepGray = Measure-Update 'lut gray' $prevHash
        $compStep = Measure-Update 'composite on' $stepGray.Cap.Hash
        if ($compStep.Cap.Rg -le 0) {
            throw "Composite mode did not render active Red+Green channels: $($compStep.Cap | ConvertTo-Json -Compress)"
        }
        $mComp = Send-Cmd 'measure'
        if ($mComp -notmatch 'mean=110(;|$)') { throw "Composite changed source measurement! Got: $mComp" }
        Save-CompositePng @('root', 'active') (Join-Path $Output '01-composite-luts.png')
        $null = Send-Cmd 'close'
        Write-Host "PASS Wave 2 hyperstack, 6 new LUTs, Fire, and Composite RGB additive display"

        # 2B. Polyline / Freeline Plot Profile + ROI Manager 8-shape round-trip
        $polyPath = Join-Path $r2 'poly16.tif'
        $null = Send-Cmd "open $polyPath"
        $null = Wait-Hwnd 'poly16.tif'

        $roiZip = Join-Path $r2 'Fiji-RoiSet.zip'
        $roiAck = Send-Cmd "roi_open $roiZip"
        if ($roiAck -ne 'rois=8') { throw "Expected rois=8 from Fiji-RoiSet.zip, got '$roiAck'" }
        $null = Wait-Hwnd 'ROI Manager'
        $roiCap = Capture-Viewport 'roi_manager'
        if ($roiCap.NonBg -le 50) { throw "ROI Manager framebuffer blank (non_bg=$($roiCap.NonBg))" }
        $r0Shape = Send-Cmd 'roi_restore 0'
        if ($r0Shape -ne 'shape-1') { throw "Expected shape-1 on roi_restore 0, got '$r0Shape'" }

        $analysis = Get-Content -Raw -LiteralPath (Join-Path $r2 'fiji-analysis.json') | ConvertFrom-Json
        $null = Send-Cmd 'select_polyline 1,1;4,3;6,2'
        $null = Send-Cmd 'profile'
        $null = Wait-Hwnd 'Plot Profile'
        $plotCap1 = Capture-Viewport 'plot'
        if ($plotCap1.NonBg -le 50) { throw "Plot Profile framebuffer blank (non_bg=$($plotCap1.NonBg))" }
        $polyTsv = Join-Path $Output 'poly3-profile.tsv'
        $null = Send-Cmd "export_plot $polyTsv"
        $rowsPoly = @(Import-Csv -LiteralPath $polyTsv -Delimiter "`t")
        $expPoly = $analysis.lineProfiles.poly16.'1x1'.poly3
        if ($rowsPoly.Count -ne $expPoly.values.Count) {
            throw "poly3 count mismatch: got $($rowsPoly.Count), expected $($expPoly.values.Count)"
        }
        for ($i = 0; $i -lt $rowsPoly.Count; $i++) {
            $dx = [Math]::Abs([double]$rowsPoly[$i].'Distance (pixels)' - [double]$expPoly.x[$i])
            $dy = [Math]::Abs([double]$rowsPoly[$i].Intensity - [double]$expPoly.values[$i])
            if ($dx -gt 1e-10 -or $dy -gt 1e-10) {
                throw "poly3 sample $i mismatch: dx=$dx dy=$dy"
            }
        }

        $null = Send-Cmd 'select_freeline 1,1;2,2;4,2;5,4;6,3'
        $null = Send-Cmd 'profile'
        $plotCap2 = Capture-Viewport 'plot'
        if ($plotCap2.Hash -eq $plotCap1.Hash) {
            throw 'Plot Profile framebuffer did not update for Freeline selection'
        }
        $freeTsv = Join-Path $Output 'free5-profile.tsv'
        $null = Send-Cmd "export_plot $freeTsv"
        $rowsFree = @(Import-Csv -LiteralPath $freeTsv -Delimiter "`t")
        $expFree = $analysis.lineProfiles.poly16.'1x1'.free5
        if ($rowsFree.Count -ne $expFree.values.Count) {
            throw "free5 count mismatch: got $($rowsFree.Count), expected $($expFree.values.Count)"
        }
        for ($i = 0; $i -lt $rowsFree.Count; $i++) {
            $dx = [Math]::Abs([double]$rowsFree[$i].'Distance (pixels)' - [double]$expFree.x[$i])
            $dy = [Math]::Abs([double]$rowsFree[$i].Intensity - [double]$expFree.values[$i])
            if ($dx -gt 1e-10 -or $dy -gt 1e-10) {
                throw "free5 sample $i mismatch: dx=$dx dy=$dy"
            }
        }
        $addAck = Send-Cmd 'roi_add'
        if ($addAck -ne 'rois=9') { throw "Expected rois=9 after roi_add, got '$addAck'" }
        $savedZip = Join-Path $Output 'exebox-RoiSet.zip'
        $null = Send-Cmd "roi_save $savedZip"
        if (-not (Test-Path -LiteralPath $savedZip) -or (Get-Item -LiteralPath $savedZip).Length -eq 0) {
            throw 'Saved exebox-RoiSet.zip missing or empty'
        }
        Save-CompositePng @('root', 'active', 'plot', 'roi_manager') (Join-Path $Output '02-polyline-profile-roimanager.png')
        $null = Send-Cmd 'close'
        Write-Host "PASS Wave 2 Polyline/Freeline Plot Profile parity (<=1e-10) & ROI Manager round-trip"
    }

    if ($runWave3) {
        # 3A. Channels Tool, ColorMode (Composite / Color / Grayscale), Channel Visibility, Stack to RGB, Arrange/Split/Merge
        $cztPath = Join-Path $r2 'czt.tif'
        $null = Send-Cmd "open $cztPath"
        $null = Wait-Hwnd 'czt.tif'
        $null = Send-Cmd 'slice 2'
        $null = Send-Cmd 'frame 2'

        $null = Send-Cmd 'channels_open'
        $null = Wait-Hwnd 'Channels'
        $chCap = Capture-Viewport 'channels'
        if ($chCap.NonBg -le 50) { throw "Channels Tool framebuffer blank (non_bg=$($chCap.NonBg))" }

        $null = Send-Cmd 'color_mode composite'
        $compBoth = Capture-Viewport 'active'
        if ($compBoth.Rg -le 0) {
            throw "Expected Red+Green composite pixels, got: $($compBoth | ConvertTo-Json -Compress)"
        }

        $null = Send-Cmd 'channel_visible 1 off'
        $ch1Off = Capture-Viewport 'active'
        if ($ch1Off.Red -ne 0 -or $ch1Off.Green -le 0) {
            throw "Disabling channel 1 did not remove Red contribution: $($ch1Off | ConvertTo-Json -Compress)"
        }
        $null = Send-Cmd 'channel_visible 1 on'
        $null = Send-Cmd 'channel_visible 2 off'
        $ch2Off = Capture-Viewport 'active'
        if ($ch2Off.Red -le 0 -or $ch2Off.Green -ne 0) {
            throw "Disabling channel 2 did not remove Green contribution: $($ch2Off | ConvertTo-Json -Compress)"
        }
        $null = Send-Cmd 'channel_visible 2 on'

        $null = Send-Cmd 'channel 2'
        $null = Send-Cmd 'color_mode color'
        $colorCap = Capture-Viewport 'active'
        if ($colorCap.Green -le 0 -or $colorCap.Red -ne 0) {
            throw "Expected Green-only pixels in Color mode C2, got: $($colorCap | ConvertTo-Json -Compress)"
        }

        $null = Send-Cmd 'color_mode grayscale'
        $gsCap = Capture-Viewport 'active'
        if ($gsCap.Gray -le 0 -or $gsCap.Red -ne 0 -or $gsCap.Green -ne 0 -or $gsCap.Blue -ne 0) {
            throw "Expected Grayscale pixels in Grayscale mode, got: $($gsCap | ConvertTo-Json -Compress)"
        }

        $null = Send-Cmd 'color_mode composite'
        $rgbTitle = Send-Cmd 'stack_to_rgb'
        if ($rgbTitle -ne 'czt.tif (RGB)') { throw "Unexpected Stack to RGB title '$rgbTitle'" }
        $null = Wait-Hwnd 'czt.tif (RGB)'
        $null = Send-Cmd 'slice 2'
        $null = Send-Cmd 'frame 2'
        $rgbCap = Capture-Viewport 'active'
        if ($rgbCap.Rg -le 0) { throw "Stack to RGB framebuffer did not preserve composite colors: $($rgbCap | ConvertTo-Json -Compress)" }
        $rgbMeas = Send-Cmd 'measure'
        if ($rgbMeas -notmatch 'c=1;') { throw "Expected single-channel RGB stack from Stack to RGB, got: $rgbMeas" }
        $null = Send-Cmd 'close'

        $null = Send-Cmd 'activate czt.tif'
        $arrAck = Send-Cmd 'arrange_channels 2,1'
        if ($arrAck -ne 'channels=2') { throw "Unexpected arrange_channels ack '$arrAck'" }
        $null = Send-Cmd 'channel 1'
        $arrMeas = Send-Cmd 'measure'
        if ($arrMeas -notmatch 'mean=111(;|$)') { throw "Expected C1 mean=111 after arrange_channels 2,1, got: $arrMeas" }
        $null = Send-Cmd 'color_mode color'
        $arrCap = Capture-Viewport 'active'
        if ($arrCap.Green -le 0 -or $arrCap.Red -ne 0) { throw "Expected Green LUT preserved on reordered C1, got: $($arrCap | ConvertTo-Json -Compress)" }
        $null = Send-Cmd 'color_mode composite'

        $splitAck = Send-Cmd 'split_channels'
        if ($splitAck -ne 'C1-czt.tif,C2-czt.tif') { throw "Unexpected split_channels ack '$splitAck'" }
        $null = Wait-Hwnd 'C1-czt.tif'
        $null = Wait-Hwnd 'C2-czt.tif'
        $mergeComp = Send-Cmd 'merge_channels composite close c1=C1-czt.tif c2=C2-czt.tif'
        if ($mergeComp -ne 'Composite') { throw "Unexpected merge_channels composite title '$mergeComp'" }
        $null = Wait-Hwnd 'Composite'
        $null = Send-Cmd 'slice 2'
        $null = Send-Cmd 'frame 2'
        $mergedCap = Capture-Viewport 'active'
        if ($mergedCap.Rg -le 0) { throw "Merged composite did not render Red+Green: $($mergedCap | ConvertTo-Json -Compress)" }
        Save-CompositePng @('root', 'active', 'channels') (Join-Path $Output '04-wave3-channels.png')
        $null = Send-Cmd 'close'
        $null = Send-Cmd 'activate czt.tif'
        $null = Send-Cmd 'close'
        $null = Send-Cmd 'channels_close'

        # 3B. Rgb16 / Rgba8 / Rgba16 creation, display, PNG+TIFF round-trip, Make Composite, RGB Split+Merge
        $null = Send-Cmd 'new_image test_rgb16 rgb16 64 64 30000'
        $null = Wait-Hwnd 'test_rgb16'
        $null = Send-Cmd 'contrast_set 0 60000'
        $rgb16Cap = Capture-Viewport 'active'
        if ($rgb16Cap.Gray -le 0) { throw "Rgb16 did not render grayscale-balanced RGB pixels: $($rgb16Cap | ConvertTo-Json -Compress)" }
        $rgb16Png = Join-Path $Output 'test_rgb16.png'
        $rgb16Tif = Join-Path $Output 'test_rgb16.tif'
        $null = Send-Cmd "save_png $rgb16Png"
        $null = Send-Cmd "save_tiff $rgb16Tif"
        $null = Send-Cmd 'close'
        foreach ($p in @($rgb16Png, $rgb16Tif)) {
            $t = Send-Cmd "open $p"
            $null = Wait-Hwnd $t
            $null = Send-Cmd 'contrast_set 0 60000'
            $c = Capture-Viewport 'active'
            if ($c.Gray -le 0) { throw "Reloaded Rgb16 '$p' failed to render: $($c | ConvertTo-Json -Compress)" }
            $null = Send-Cmd 'close'
        }

        $null = Send-Cmd 'new_image test_rgba8 rgba8 64 64 180'
        $null = Wait-Hwnd 'test_rgba8'
        $rgba8Cap = Capture-Viewport 'active'
        if ($rgba8Cap.Gray -le 0) { throw "Rgba8 did not render pixels: $($rgba8Cap | ConvertTo-Json -Compress)" }
        $rgba8Png = Join-Path $Output 'test_rgba8.png'
        $rgba8Tif = Join-Path $Output 'test_rgba8.tif'
        $null = Send-Cmd "save_png $rgba8Png"
        $null = Send-Cmd "save_tiff $rgba8Tif"
        $mcAck = Send-Cmd 'make_composite'
        if ($mcAck -ne 'test_rgba8;channels=4') { throw "Expected 4-channel composite from Rgba8, got '$mcAck'" }
        $null = Send-Cmd 'channel 4'
        $alphaMeas = Send-Cmd 'measure'
        if ($alphaMeas -notmatch 'mean=255(;|$)') { throw "Expected alpha channel mean=255, got: $alphaMeas" }
        $null = Send-Cmd 'close'
        foreach ($p in @($rgba8Png, $rgba8Tif)) {
            $t = Send-Cmd "open $p"
            $null = Wait-Hwnd $t
            $c = Capture-Viewport 'active'
            if ($c.Gray -le 0) { throw "Reloaded Rgba8 '$p' failed to render: $($c | ConvertTo-Json -Compress)" }
            $null = Send-Cmd 'close'
        }

        $null = Send-Cmd 'new_image test_rgba16 rgba16 64 64 40000'
        $null = Wait-Hwnd 'test_rgba16'
        $null = Send-Cmd 'contrast_set 0 60000'
        $rgba16Cap = Capture-Viewport 'active'
        if ($rgba16Cap.Gray -le 0) { throw "Rgba16 did not render pixels: $($rgba16Cap | ConvertTo-Json -Compress)" }
        $rgba16Png = Join-Path $Output 'test_rgba16.png'
        $rgba16Tif = Join-Path $Output 'test_rgba16.tif'
        $null = Send-Cmd "save_png $rgba16Png"
        $null = Send-Cmd "save_tiff $rgba16Tif"
        $splitRgba = Send-Cmd 'split_channels'
        if ($splitRgba -ne 'test_rgba16 (red),test_rgba16 (green),test_rgba16 (blue),test_rgba16 (alpha)') {
            throw "Unexpected split_channels on Rgba16: '$splitRgba'"
        }
        $mergeRgb = Send-Cmd 'merge_channels rgb close "c1=test_rgba16 (red)" "c2=test_rgba16 (green)" "c3=test_rgba16 (blue)"'
        if ($mergeRgb -ne 'RGB') { throw "Unexpected merge_channels rgb title '$mergeRgb'" }
        $null = Wait-Hwnd 'RGB'
        $null = Send-Cmd 'contrast_set 0 60000'
        $mergedRgbCap = Capture-Viewport 'active'
        if ($mergedRgbCap.Gray -le 0) { throw "Merged Rgb16 did not render: $($mergedRgbCap | ConvertTo-Json -Compress)" }
        $null = Send-Cmd 'close'
        $null = Send-Cmd 'activate test_rgba16 (alpha)'
        $null = Send-Cmd 'close'
        $null = Send-Cmd 'activate test_rgba16'
        $null = Send-Cmd 'close'
        foreach ($p in @($rgba16Png, $rgba16Tif)) {
            $t = Send-Cmd "open $p"
            $null = Wait-Hwnd $t
            $null = Send-Cmd 'contrast_set 0 60000'
            $c = Capture-Viewport 'active'
            if ($c.Gray -le 0) { throw "Reloaded Rgba16 '$p' failed to render: $($c | ConvertTo-Json -Compress)" }
            $null = Send-Cmd 'close'
        }

        Write-Host "PASS Wave 3 Channels Tool, ColorMode, Split/Merge/Arrange/MakeComposite/StackToRGB, and Rgb16/Rgba8/Rgba16"
    }

    if ($runWave4) {
        # 4A. Duplicate stack + save_tiff_stack + reopen + Z Project (Average/Sum/Min/StdDev/Median)
        $cztPath = Join-Path $r2 'czt.tif'
        $null = Send-Cmd "open $cztPath"
        $null = Wait-Hwnd 'czt.tif'

        $dupTitle = Send-Cmd 'duplicate title=czt-sub slices=1-2'
        if ($dupTitle -ne 'czt-sub') { throw "Unexpected duplicate title '$dupTitle'" }
        $null = Wait-Hwnd 'czt-sub'
        $wave4StackTif = Join-Path $Output 'wave4-stack.tif'
        if (Test-Path -LiteralPath $wave4StackTif) { Remove-Item -LiteralPath $wave4StackTif -Force }
        $null = Send-Cmd "save_tiff_stack $wave4StackTif"
        $savedState = Send-Cmd 'state'
        if ($savedState -notmatch 'dirty=false;') { throw "Expected dirty=false after save_tiff_stack, got: $savedState" }
        $null = Send-Cmd 'close'
        $null = Send-Cmd 'activate czt.tif'
        $null = Send-Cmd 'close'

        $reopenedTitle = Send-Cmd "open $wave4StackTif"
        if ($reopenedTitle -ne 'wave4-stack.tif') { throw "Unexpected reopened stack title '$reopenedTitle'" }
        $null = Wait-Hwnd 'wave4-stack.tif'
        $null = Send-Cmd 'channel 2'
        $null = Send-Cmd 'slice 2'
        $null = Send-Cmd 'frame 2'
        $reopenedMeas = Send-Cmd 'measure'
        if ($reopenedMeas -notmatch 'mean=111(;|$)') { throw "Expected C2/Z2/T2 mean=111 in reopened stack, got: $reopenedMeas" }

        $null = Send-Cmd 'channel 1'
        $null = Send-Cmd 'frame 1'
        foreach ($proj in @(
            @{ Mode = 'average'; Prefix = 'AVG'; Mean = '5' },
            @{ Mode = 'sum';     Prefix = 'SUM'; Mean = '10' },
            @{ Mode = 'min';     Prefix = 'MIN'; Mean = '0' },
            @{ Mode = 'stddev';  Prefix = 'STD'; Mean = '7\.07106\d*' },
            @{ Mode = 'median';  Prefix = 'MED'; Mean = '5' }
        )) {
            $pTitle = Send-Cmd "z_project $($proj.Mode) 1 2"
            $expectedTitle = "$($proj.Prefix)_wave4-stack.tif"
            if ($pTitle -ne $expectedTitle) { throw "Expected $expectedTitle, got '$pTitle'" }
            $null = Wait-Hwnd $expectedTitle
            $pMeas = Send-Cmd 'measure'
            if ($pMeas -notmatch "mean=$($proj.Mean)(;|$)") {
                throw "Expected $($proj.Mode) z_project mean=$($proj.Mean), got: $pMeas"
            }
            $null = Send-Cmd 'close'
            $null = Send-Cmd 'activate wave4-stack.tif'
        }
        $null = Send-Cmd 'close'

        # 4B. Math (Multiply/Divide), Edit (Invert/Fill/ClearOutside), and Multi-step Undo/Redo
        $null = Send-Cmd 'new_image w4_edit gray8 16 16 10'
        $null = Wait-Hwnd 'w4_edit'
        $null = Send-Cmd 'math_op mul 3'
        $null = Send-Cmd 'math_op div 2'
        $null = Send-Cmd 'invert'
        $null = Send-Cmd 'select_rect 4 4 12 12'
        $null = Send-Cmd 'fill 200'
        $mFill = Send-Cmd 'measure'
        if ($mFill -notmatch 'mean=200(;|$)') { throw "Expected mean=200 after fill, got: $mFill" }
        $null = Send-Cmd 'undo'
        $mUndo1 = Send-Cmd 'measure'
        if ($mUndo1 -notmatch 'mean=240(;|$)') { throw "Expected mean=240 after 1st undo, got: $mUndo1" }
        $null = Send-Cmd 'undo'
        $mUndo2 = Send-Cmd 'measure'
        if ($mUndo2 -notmatch 'mean=15(;|$)') { throw "Expected mean=15 after 2nd undo, got: $mUndo2" }
        $null = Send-Cmd 'redo'
        $mRedo1 = Send-Cmd 'measure'
        if ($mRedo1 -notmatch 'mean=240(;|$)') { throw "Expected mean=240 after 1st redo, got: $mRedo1" }
        $null = Send-Cmd 'redo'
        $mRedo2 = Send-Cmd 'measure'
        if ($mRedo2 -notmatch 'mean=200(;|$)') { throw "Expected mean=200 after 2nd redo, got: $mRedo2" }
        $null = Send-Cmd 'clear_outside 0'
        $null = Send-Cmd 'deselect'
        $mOutside = Send-Cmd 'measure'
        if ($mOutside -notmatch 'mean=50(;|$)') { throw "Expected mean=50 after clear_outside, got: $mOutside" }
        $null = Send-Cmd 'close'

        # 4C. Auto Threshold + Binary Fill Holes + Analyze Particles (exclude_edges, add_to_manager, show=outlines)
        $tpPath = Join-Path $r2 'two-particles.tif'
        $null = Send-Cmd "open $tpPath"
        $null = Wait-Hwnd 'two-particles.tif'
        $threshAck = Send-Cmd 'auto_threshold default apply'
        if ($threshAck -notmatch 'applied=true') { throw "Expected auto_threshold apply, got: $threshAck" }
        $null = Send-Cmd 'binary_op fill_holes'
        $apAck = Send-Cmd 'analyze_particles exclude_edges add_to_manager show=outlines'
        if ($apAck -notmatch 'particles=2;' -or $apAck -notmatch 'active=Drawing of two-particles\.tif') {
            throw "Unexpected analyze_particles result: $apAck"
        }
        $null = Wait-Hwnd 'Drawing of two-particles.tif'
        $outCap = Capture-Viewport 'active'
        if ($outCap.Gray -le 0) { throw "Analyze Particles Outlines window rendered no pixels: $($outCap | ConvertTo-Json -Compress)" }
        $w4Csv = Join-Path $Output 'wave4-particles.csv'
        $null = Send-Cmd "export_results $w4Csv"
        $w4Rows = @(Import-Csv -LiteralPath $w4Csv)
        $lastTwo = $w4Rows[-2..-1]
        if ([double]$lastTwo[0].Perimeter -le 0 -or [double]$lastTwo[0].Circularity -le 0 -or
            [double]$lastTwo[1].Perimeter -le 0 -or [double]$lastTwo[1].Circularity -le 0) {
            throw "Expected non-zero Perimeter and Circularity in exported Results CSV: $($lastTwo | ConvertTo-Json -Compress)"
        }
        Save-CompositePng @('root', 'active', 'results', 'roi_manager') (Join-Path $Output '05-wave4-particles-outlines.png')
        $null = Send-Cmd 'close'
        $null = Send-Cmd 'activate two-particles.tif'
        $null = Send-Cmd 'close'

        Write-Host "PASS Wave 4 save_tiff_stack, Z Project (Avg/Sum/Min/SD/Med), Duplicate stack, Undo/Redo, Auto Threshold, Binary FillHoles, and Analyze Particles"
    }

    if ($runStack -or $runPerf) {
        $t1Path = Join-Path $r0 't1-head.tif'
        $t1Title = Send-Cmd "open $t1Path"
        if ($t1Title -ne 't1-head.tif') { throw "Expected t1-head.tif, got '$t1Title'" }
        $null = Wait-Hwnd 't1-head.tif'
        $t1Cap0 = Capture-Viewport 'active'
        if ($t1Cap0.NonBg -le 100) { throw "t1-head.tif framebuffer blank (non_bg=$($t1Cap0.NonBg))" }

        if ($runStack) {
            if ($runWave2) {
                $rPoly = Send-Cmd 'roi_restore 6'
                $sPoly = Send-Cmd 'state'
                $rFree = Send-Cmd 'roi_restore 7'
                $sFree = Send-Cmd 'state'
                if ($rPoly -ne 'shape-7' -or $sPoly -notmatch 'z=7;' -or $rFree -ne 'shape-8' -or $sFree -notmatch 'z=8;') {
                    throw "Unexpected ROI restore C/Z/T state: $rPoly ($sPoly) / $rFree ($sFree)"
                }
            }
            $null = Measure-Update 'slice 65' (Capture-Viewport 'active').Hash
            $null = Send-Cmd 'select_rect 65 91 97 107'
            $null = Send-Cmd 'measure'
            $null = Wait-Hwnd 'Results'
            $resCap = Capture-Viewport 'results'
            if ($resCap.NonBg -le 50) { throw "Results framebuffer blank (non_bg=$($resCap.NonBg))" }
            $csvPath = Join-Path $Output 'Results.csv'
            $null = Send-Cmd "export_results $csvPath"
            $lastRow = @(Import-Csv -LiteralPath $csvPath)[-1]
            if ($lastRow.Image -ne 't1-head.tif' -or $lastRow.Slice -ne '65' -or
                $lastRow.Count -ne '512' -or $lastRow.Sum -ne '60110' -or
                $lastRow.Mean -ne '117.40234375' -or $lastRow.'Area Unit' -ne 'mm^2' -or
                [Math]::Abs([double]$lastRow.Area - 1152.0023040034562) -gt 1e-9) {
                throw "Unexpected T1 slice 65 measurement: $($lastRow | ConvertTo-Json -Compress)"
            }
            Save-CompositePng @('root', 'active', 'results') (Join-Path $Output '03-t1-stack-results.png')

            $gelPath = Join-Path $r0 'gel.gif'
            $null = Send-Cmd "open $gelPath"
            $null = Wait-Hwnd 'gel.gif'
            $gelCap = Capture-Viewport 'active'
            if ($gelCap.NonBg -le 100) { throw "gel.gif framebuffer blank (non_bg=$($gelCap.NonBg))" }
            $null = Send-Cmd 'close'
            $null = Send-Cmd 'activate t1-head.tif'
            Write-Host "PASS T1 stack slice-65 exact measurement, Results window, and gel.gif GL render"
        }

        if ($runPerf) {
            $null = Send-Cmd 'slice 65'
            $latPath = Join-Path $Output 'exebox-latency.csv'
            'scenario,trial,ms' | Set-Content -Encoding utf8 $latPath
            $curHash = (Capture-Viewport 'active').Hash
            $invariant = [Globalization.CultureInfo]::InvariantCulture
            for ($i = 0; $i -lt 30; $i++) {
                $sliceCmd = if ($i % 2 -eq 0) { 'next_slice' } else { 'prev_slice' }
                $s = Measure-Update $sliceCmd $curHash
                $curHash = $s.Cap.Hash
                "slice,$i,$($s.Ms.ToString('F4', $invariant))" | Add-Content -Encoding utf8 $latPath

                $zoomCmd = if ($i % 2 -eq 0) { 'zoom_in' } else { 'zoom_out' }
                $z = Measure-Update $zoomCmd $curHash
                $curHash = $z.Cap.Hash
                "zoom,$i,$($z.Ms.ToString('F4', $invariant))" | Add-Content -Encoding utf8 $latPath

                $cCmd = if ($i % 2 -eq 0) { 'contrast_set 0 1200' } else { 'contrast_set 300 2400' }
                $c = Measure-Update $cCmd $curHash
                $curHash = $c.Cap.Hash
                "contrast,$i,$($c.Ms.ToString('F4', $invariant))" | Add-Content -Encoding utf8 $latPath
            }
            $rows = Import-Csv -LiteralPath $latPath
            foreach ($k in @('slice', 'zoom', 'contrast')) {
                $vals = ($rows | Where-Object { $_.scenario -eq $k } | ForEach-Object { [double]$_.ms }) | Sort-Object
                $n = $vals.Count
                $p50 = ($vals[[int]($n / 2) - 1] + $vals[[int]($n / 2)]) / 2.0
                $p95 = $vals[[int][Math]::Ceiling(0.95 * $n) - 1]
                Write-Host ("PERF {0,-10}: n={1}, p50={2:F2} ms, p95={3:F2} ms, max={4:F2} ms" -f $k, $n, $p50, $p95, $vals[$n - 1])
            }
        }
    }

    $null = Send-Cmd 'quit'
    if (-not $proc.WaitForExit(5000)) { throw 'desktop_smoke did not exit after quit' }
    if ($proc.ExitCode -ne 0) { throw "desktop_smoke exited with code $($proc.ExitCode)" }
    Write-Host "PASS exebox GUI smoke suite '$Suite' completed cleanly"
} finally {
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force }
}
