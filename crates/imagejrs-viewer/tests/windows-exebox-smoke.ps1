# Self-contained isolated-desktop (exebox) GUI & PrintWindow smoke suite for ImageJRS.
param(
    [string]$Binary = 'target/release/examples/desktop_smoke.exe',
    [string]$R0Inputs = 'target/fiji-r0/inputs',
    [string]$R2Fixtures = 'target/fiji-r2/fixtures',
    [string]$Output = 'target/fiji-r3/exebox-smoke',
    [ValidateSet('All', 'Wave2', 'Stack', 'Perf')][string]$Suite = 'All'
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
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;

public static class ExeboxCapture {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lp);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder sb, int cap);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdcBlt, uint nFlags);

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

    public static Bitmap CaptureClient(IntPtr hwnd) {
        RECT r;
        if (!GetClientRect(hwnd, out r) || r.Right <= 0 || r.Bottom <= 0) {
            throw new InvalidOperationException("Invalid window client rect");
        }
        var bmp = new Bitmap(r.Right, r.Bottom, PixelFormat.Format32bppArgb);
        using (var g = Graphics.FromImage(bmp)) {
            IntPtr hdc = g.GetHdc();
            try {
                if (!PrintWindow(hwnd, hdc, 3)) {
                    throw new InvalidOperationException("PrintWindow failed");
                }
            } finally {
                g.ReleaseHdc(hdc);
            }
        }
        return bmp;
    }

    public static string CaptureInfo(IntPtr hwnd, out int nonBlack, out int width, out int height) {
        using (var bmp = CaptureClient(hwnd)) {
            width = bmp.Width;
            height = bmp.Height;
            var data = bmp.LockBits(
                new Rectangle(0, 0, width, height),
                ImageLockMode.ReadOnly,
                PixelFormat.Format32bppArgb
            );
            try {
                int len = height * Math.Abs(data.Stride);
                var bytes = new byte[len];
                Marshal.Copy(data.Scan0, bytes, 0, len);
                int count = 0;
                int stride = Math.Abs(data.Stride);
                for (int y = 0; y < height; y += 2) {
                    int row = y * stride;
                    for (int x = 0; x < width; x += 2) {
                        int i = row + x * 4;
                        if (bytes[i] != 0 || bytes[i + 1] != 0 || bytes[i + 2] != 0) count++;
                    }
                }
                nonBlack = count;
                using (var sha = SHA256.Create()) {
                    return BitConverter.ToString(sha.ComputeHash(bytes)).Replace("-", "");
                }
            } finally {
                bmp.UnlockBits(data);
            }
        }
    }

    public static int[] SampleCanvasStats(IntPtr hwnd) {
        // Returns [gray, red, green, blue, cyan, magenta, yellow, rgActive, total]
        using (var bmp = CaptureClient(hwnd)) {
            int x0 = (int)(bmp.Width * 0.30);
            int x1 = (int)(bmp.Width * 0.70);
            int y0 = (int)(bmp.Height * 0.30);
            int y1 = (int)(bmp.Height * 0.70);
            int gray = 0, red = 0, green = 0, blue = 0, cyan = 0, magenta = 0, yellow = 0, rg = 0, total = 0;
            for (int y = y0; y < y1; y += 2) {
                for (int x = x0; x < x1; x += 2) {
                    Color c = bmp.GetPixel(x, y);
                    total++;
                    int r = c.R, g = c.G, b = c.B;
                    if (Math.Abs(r - g) <= 2 && Math.Abs(g - b) <= 2 && r > 0) gray++;
                    if (r > g + 15 && r > b + 15) red++;
                    if (g > r + 15 && g > b + 15) green++;
                    if (b > r + 15 && b > g + 15) blue++;
                    if (g > r + 15 && b > r + 15) cyan++;
                    if (r > g + 15 && b > g + 15) magenta++;
                    if (r > b + 15 && g > b + 15) yellow++;
                    if (r > 20 && g > 20) rg++;
                }
            }
            return new int[] { gray, red, green, blue, cyan, magenta, yellow, rg, total };
        }
    }

    public static void SaveCompositePng(IntPtr[] hwnds, string destPath) {
        var bmps = new List<Bitmap>();
        try {
            int totalW = 12;
            int maxH = 0;
            foreach (var hwnd in hwnds) {
                var bmp = CaptureClient(hwnd);
                bmps.Add(bmp);
                totalW += bmp.Width + 12;
                if (bmp.Height + 24 > maxH) maxH = bmp.Height + 24;
            }
            using (var canvas = new Bitmap(Math.Max(1, totalW), Math.Max(1, maxH)))
            using (var g = Graphics.FromImage(canvas)) {
                g.Clear(Color.FromArgb(224, 228, 232));
                int x = 12;
                foreach (var bmp in bmps) {
                    g.DrawImageUnscaled(bmp, x, 12);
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
        $h = [ExeboxCapture]::FindWindow([uint32]$proc.Id, $Title)
        if ($h -ne [IntPtr]::Zero) { $h }
    } "window '$Title'"
}

function Get-Hash([IntPtr]$Hwnd) {
    $nb = 0; $w = 0; $h = 0
    $hash = [ExeboxCapture]::CaptureInfo($Hwnd, [ref]$nb, [ref]$w, [ref]$h)
    return [pscustomobject]@{ Hash = $hash; NonBlack = $nb; Width = $w; Height = $h }
}

function Wait-PixelChange([IntPtr]$Hwnd, [string]$BeforeHash, [scriptblock]$Trigger) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $res = & $Trigger
    while ($sw.ElapsedMilliseconds -lt 3000) {
        $info = Get-Hash $Hwnd
        if ($info.Hash -ne $BeforeHash) {
            return [pscustomobject]@{ Ms = $sw.Elapsed.TotalMilliseconds; Info = $info; Ack = $res }
        }
        Start-Sleep -Milliseconds 1
    }
    throw "PrintWindow pixels did not change within 3000ms"
}

try {
    # 1. Verify root window PrintWindow + UIA controls (including Wave 2 tools).
    $rootHwnd = Wait-Hwnd 'ImageJRS'
    $rootInfo = Wait-Until {
        $info = Get-Hash $rootHwnd
        if ($info.NonBlack -gt 50) { $info }
    } 'root window render'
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
    Write-Host "PASS UIA root toolbar ($($rootInfo.Width)x$($rootInfo.Height), nonBlack=$($rootInfo.NonBlack))"

    $runWave2 = $Suite -in @('All', 'Wave2')
    $runStack = $Suite -in @('All', 'Stack')
    $runPerf = $Suite -in @('All', 'Perf')

    if ($runWave2) {
        # 2A. Hyperstack C/Z/T + Project + 6 LUTs + Composite on czt.tif
        $cztPath = Join-Path $r2 'czt.tif'
        $openedTitle = Send-Cmd "open $cztPath"
        if ($openedTitle -ne 'czt.tif') { throw "Unexpected title '$openedTitle'" }
        $cztHwnd = Wait-Hwnd 'czt.tif'
        $null = Wait-Until { (Get-Hash $cztHwnd).NonBlack -gt 50 } 'czt.tif render'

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
        $grayInfo = Get-Hash $cztHwnd
        $grayStats = [ExeboxCapture]::SampleCanvasStats($cztHwnd)
        if ($grayStats[0] -le 0 -or $grayStats[1] -ne 0 -or $grayStats[2] -ne 0 -or $grayStats[3] -ne 0) {
            throw "Expected pure grayscale canvas for Gray LUT, got stats=$($grayStats -join ',')"
        }

        $prevHash = $grayInfo.Hash
        $lutExpect = @(
            @{ Name = 'fire'; Index = 1; Label = 'warm/red' },
            @{ Name = 'red'; Index = 1; Label = 'red' },
            @{ Name = 'green'; Index = 2; Label = 'green' },
            @{ Name = 'blue'; Index = 3; Label = 'blue' },
            @{ Name = 'cyan'; Index = 4; Label = 'cyan' },
            @{ Name = 'magenta'; Index = 5; Label = 'magenta' },
            @{ Name = 'yellow'; Index = 6; Label = 'yellow' }
        )
        foreach ($item in $lutExpect) {
            $step = Wait-PixelChange $cztHwnd $prevHash { Send-Cmd "lut $($item.Name)" }
            $prevHash = $step.Info.Hash
            $stats = [ExeboxCapture]::SampleCanvasStats($cztHwnd)
            if ($stats[$item.Index] -le 0) {
                throw "LUT '$($item.Name)' did not produce expected $($item.Label) pixels: $($stats -join ',')"
            }
        }
        $stepGray = Wait-PixelChange $cztHwnd $prevHash { Send-Cmd 'lut gray' }
        $compStep = Wait-PixelChange $cztHwnd $stepGray.Info.Hash { Send-Cmd 'composite on' }
        $compStats = [ExeboxCapture]::SampleCanvasStats($cztHwnd)
        if ($compStats[7] -le 0) {
            throw "Composite mode did not render active Red+Green channels: $($compStats -join ',')"
        }
        $mComp = Send-Cmd 'measure'
        if ($mComp -notmatch 'mean=110(;|$)') { throw "Composite changed source measurement! Got: $mComp" }
        [ExeboxCapture]::SaveCompositePng(@($rootHwnd, $cztHwnd), (Join-Path $Output '01-composite-luts.png'))
        $null = Send-Cmd 'close'
        Write-Host "PASS Wave 2 hyperstack, 6 new LUTs, Fire, and Composite RGB additive display"

        # 2B. Polyline / Freeline Plot Profile + ROI Manager 8-shape round-trip
        $polyPath = Join-Path $r2 'poly16.tif'
        $null = Send-Cmd "open $polyPath"
        $polyHwnd = Wait-Hwnd 'poly16.tif'
        $null = Wait-Until { (Get-Hash $polyHwnd).NonBlack -gt 50 } 'poly16.tif render'

        $roiZip = Join-Path $r2 'Fiji-RoiSet.zip'
        $roiAck = Send-Cmd "roi_open $roiZip"
        if ($roiAck -ne 'rois=8') { throw "Expected rois=8 from Fiji-RoiSet.zip, got '$roiAck'" }
        $roiHwnd = Wait-Hwnd 'ROI Manager'
        $null = Wait-Until { (Get-Hash $roiHwnd).NonBlack -gt 50 } 'ROI Manager render'
        $rPoly = Send-Cmd 'roi_restore 6'
        $rFree = Send-Cmd 'roi_restore 7'
        if (-not $rPoly -or -not $rFree) { throw 'Failed to restore Polyline/Freeline ROIs from Fiji-RoiSet.zip' }
        $savedZip = Join-Path $Output 'exebox-RoiSet.zip'
        $null = Send-Cmd "roi_save $savedZip"
        if (-not (Test-Path -LiteralPath $savedZip) -or (Get-Item -LiteralPath $savedZip).Length -eq 0) {
            throw 'Saved exebox-RoiSet.zip missing or empty'
        }

        $analysis = Get-Content -Raw -LiteralPath (Join-Path $r2 'fiji-analysis.json') | ConvertFrom-Json
        $null = Send-Cmd 'select_polyline 1,1;4,3;6,2'
        $null = Send-Cmd 'profile'
        $plotHwnd = Wait-Hwnd 'Plot Profile'
        $plotInfo1 = Wait-Until {
            $info = Get-Hash $plotHwnd
            if ($info.NonBlack -gt 50) { $info }
        } 'Plot Profile render (poly3)'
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
        $stepFree = Wait-PixelChange $plotHwnd $plotInfo1.Hash { Send-Cmd 'profile' }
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
        [ExeboxCapture]::SaveCompositePng(@($rootHwnd, $polyHwnd, $plotHwnd, $roiHwnd), (Join-Path $Output '02-polyline-profile-roimanager.png'))
        $null = Send-Cmd 'close'
        Write-Host "PASS Wave 2 Polyline/Freeline Plot Profile parity (<=1e-10) & 8-ROI Manager round-trip"
    }

    if ($runStack -or $runPerf) {
        $t1Path = Join-Path $r0 't1-head.tif'
        $t1Title = Send-Cmd "open $t1Path"
        if ($t1Title -ne 't1-head.tif') { throw "Expected t1-head.tif, got '$t1Title'" }
        $t1Hwnd = Wait-Hwnd 't1-head.tif'
        $t1Hash0 = (Wait-Until {
            $info = Get-Hash $t1Hwnd
            if ($info.NonBlack -gt 50) { $info }
        } 't1-head.tif slice 1 render').Hash

        if ($runStack) {
            $step65 = Wait-PixelChange $t1Hwnd $t1Hash0 { Send-Cmd 'slice 65' }
            $null = Send-Cmd 'select_rect 65 91 97 107'
            $m65 = Send-Cmd 'measure'
            $resultsHwnd = Wait-Hwnd 'Results'
            $null = Wait-Until { (Get-Hash $resultsHwnd).NonBlack -gt 50 } 'Results window render'
            $csvPath = Join-Path $Output 'Results.csv'
            $null = Send-Cmd "export_results $csvPath"
            $lastRow = @(Import-Csv -LiteralPath $csvPath)[-1]
            if ($lastRow.Image -ne 't1-head.tif' -or $lastRow.Slice -ne '65' -or
                $lastRow.Count -ne '512' -or $lastRow.Sum -ne '60110' -or
                $lastRow.Mean -ne '117.40234375' -or $lastRow.'Area Unit' -ne 'mm^2' -or
                [Math]::Abs([double]$lastRow.Area - 1152.0023040034562) -gt 1e-9) {
                throw "Unexpected T1 slice 65 measurement: $($lastRow | ConvertTo-Json -Compress)"
            }
            [ExeboxCapture]::SaveCompositePng(@($rootHwnd, $t1Hwnd, $resultsHwnd), (Join-Path $Output '03-t1-stack-results.png'))

            $gelPath = Join-Path $r0 'gel.gif'
            $null = Send-Cmd "open $gelPath"
            $gelHwnd = Wait-Hwnd 'gel.gif'
            $null = Wait-Until { (Get-Hash $gelHwnd).NonBlack -gt 50 } 'gel.gif render'
            $null = Send-Cmd 'close'
            $null = Send-Cmd 'activate t1-head.tif'
            Write-Host "PASS T1 stack slice-65 exact measurement, Results window, and gel.gif render"
        }

        if ($runPerf) {
            $null = Send-Cmd 'slice 65'
            $latPath = Join-Path $Output 'exebox-latency.csv'
            'scenario,trial,ms' | Set-Content -Encoding utf8 $latPath
            $curHash = (Get-Hash $t1Hwnd).Hash
            $invariant = [Globalization.CultureInfo]::InvariantCulture
            for ($i = 0; $i -lt 30; $i++) {
                $sliceCmd = if ($i % 2 -eq 0) { 'next_slice' } else { 'prev_slice' }
                $s = Wait-PixelChange $t1Hwnd $curHash { Send-Cmd $sliceCmd }
                $curHash = $s.Info.Hash
                "slice,$i,$($s.Ms.ToString('F4', $invariant))" | Add-Content -Encoding utf8 $latPath

                $zoomCmd = if ($i % 2 -eq 0) { 'zoom_in' } else { 'zoom_out' }
                $z = Wait-PixelChange $t1Hwnd $curHash { Send-Cmd $zoomCmd }
                $curHash = $z.Info.Hash
                "zoom,$i,$($z.Ms.ToString('F4', $invariant))" | Add-Content -Encoding utf8 $latPath

                $cCmd = if ($i % 2 -eq 0) { 'contrast_set 0 1200' } else { 'contrast_set 300 2400' }
                $c = Wait-PixelChange $t1Hwnd $curHash { Send-Cmd $cCmd }
                $curHash = $c.Info.Hash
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
