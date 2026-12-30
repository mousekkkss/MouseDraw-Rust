# Manual workflow only. No installed application, desktop snapshot or personal
# input is ever needed. Image data lives in memory on the disposable runner.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
    !$IsWindows -or !$env:RUNNER_TEMP) { throw 'Use the hosted Windows preview workflow' }
$inbox = Join-Path $env:RUNNER_TEMP 'preview'
$root = Join-Path $env:RUNNER_TEMP ("drawing-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$packed = Join-Path $inbox 'MouseDraw-Rust-Windows-x64-portable.zip'
$checks = Get-Content -LiteralPath (Join-Path $inbox 'Windows-SHA256SUMS.txt')
function Assert-PreviewBytes([string]$Path) {
    $name = [IO.Path]::GetFileName($Path)
    $value = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($checks -cnotcontains "$value  $name") { throw "Unexpected preview hash for $name" }
}
Assert-PreviewBytes $packed
$zip = [IO.Compression.ZipFile]::OpenRead($packed)
$program = Join-Path $root 'MouseDraw-Rust.exe'
try {
    if ($zip.Entries.Count -ne 1 -or $zip.Entries[0].FullName -cne 'MouseDraw-Rust.exe') {
        throw 'Expected one portable executable'
    }
    [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.Entries[0], $program, $false)
} finally { $zip.Dispose() }
Assert-PreviewBytes $program
& {
    param($binary)
    . (Join-Path $PSScriptRoot 'update-mousedraw.ps1')
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($binary).ProductVersion
    Assert-MdWindowsPe -File $binary -Version $version -Preview
} $program

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class NativeCanvasProbe {
    [StructLayout(LayoutKind.Sequential)]
    public struct Bounds { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential)]
    public struct Origin { public int x, y; }
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int len);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string type, string name);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr SendMessageTimeout(IntPtr window, int message, IntPtr wparam,
        System.Text.StringBuilder text, uint flags, uint milliseconds, out IntPtr unused);
    public static string Describe(IntPtr window) {
        var caption = new System.Text.StringBuilder(1024);
        GetClassName(window, caption, caption.Capacity);
        if (caption.ToString() != "#32770") return caption.ToString();
        // Only read static explanatory text in an error dialog in this
        // process. Never inspect editable controls, input fields or a desktop.
        var part = IntPtr.Zero;
        for (int i = 0; i < 6; ++i) {
            part = FindWindowEx(window, part, "Static", null);
            if (part == IntPtr.Zero) break;
            IntPtr result;
            var text = new System.Text.StringBuilder(1024);
            SendMessageTimeout(part, 0x000D, (IntPtr)text.Capacity, text, 2, 500, out result);
            if (text.Length != 0) caption.Append(" ").Append(text);
        }
        return caption.ToString();
    }
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Bounds rect);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr window, ref Origin p);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window, int x, int y, int w, int h, bool paint);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint id);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll", EntryPoint="PostMessageW")]
    public static extern bool PostMessage(IntPtr window, uint msg, UIntPtr key, IntPtr at);
    public static void Send(IntPtr window, uint msg, uint buttons, int x, int y) {
        if (!PostMessage(window, msg, (UIntPtr)buttons, (IntPtr)((y << 16) | x)))
            throw new Exception("Native input message rejected");
    }
}
'@
$null = [NativeCanvasProbe]::SetThreadDpiAwarenessContext([IntPtr](-4))

# The only input is a generated, flat mint sheet. It doubles as a locator for
# the canvas after a change in desktop DPI, monitor size or sidebar geometry.
$source = Join-Path $root 'synthetic.png'
$sheet = [Drawing.Bitmap]::new(768,432)
$pen = [Drawing.Graphics]::FromImage($sheet)
try {
    $pen.Clear([Drawing.Color]::FromArgb(43,213,141))
    $sheet.Save($source,[Drawing.Imaging.ImageFormat]::Png)
} finally { $pen.Dispose(); $sheet.Dispose() }
$before = (Get-FileHash -LiteralPath $source).Hash
$info = [Diagnostics.ProcessStartInfo]::new($program)
$info.WorkingDirectory = $root
$info.UseShellExecute = $false
$info.ArgumentList.Add($source)
$info.Environment['LOCALAPPDATA'] = $root
$info.Environment['APPDATA'] = $root
$info.Environment.Remove('GH_TOKEN') | Out-Null
$info.Environment.Remove('GITHUB_TOKEN') | Out-Null

function Get-DrawingHandle {
    $client.Refresh()
    if ($client.HasExited) { throw "Application exited with $($client.ExitCode)" }
    $window = $client.MainWindowHandle
    if (!$window) { return [IntPtr]::Zero }
    $ownerId = [uint32]0
    $null = [NativeCanvasProbe]::GetWindowThreadProcessId($window,[ref]$ownerId)
    if ($ownerId -ne $client.Id) { throw 'Window owner mismatch' }
    if ($client.MainWindowTitle -notmatch '^MouseDraw\s+[0-9]') {
        $diagnostic = [NativeCanvasProbe]::Describe($window) -replace '[\r\n]+',' '
        if ($diagnostic.StartsWith('#32770')) { throw "Preview startup dialog $diagnostic" }
        if (!$script:noticed) {
            Write-Host "Waiting for the drawing window. Temporary window class $diagnostic"
            $script:noticed = $true
        }
        return [IntPtr]::Zero
    }
    return $window
}

function Read-SheetPixels([IntPtr]$Window,[bool]$FromDesktop) {
    $rect = [NativeCanvasProbe+Bounds]::new()
    if (![NativeCanvasProbe]::GetClientRect($Window,[ref]$rect)) { return }
    if ($rect.right -lt 320 -or $rect.bottom -lt 240) { return }
    $frame = [Drawing.Bitmap]::new($rect.right,$rect.bottom)
    $surface = [Drawing.Graphics]::FromImage($frame)
    try {
        if ($FromDesktop) {
            $base = [NativeCanvasProbe+Origin]::new()
            if (![NativeCanvasProbe]::ClientToScreen($Window,[ref]$base)) { return }
            $surface.CopyFromScreen($base.x,$base.y,0,0,$frame.Size)
        } else {
            $dc = $surface.GetHdc()
            try {
                if (![NativeCanvasProbe]::PrintWindow($Window,$dc,3)) { return }
            } finally { $surface.ReleaseHdc($dc) }
        }
        $lo = $rect.right
        $hi = 0
        $top = $rect.bottom
        $bottom = 0
        $count = 0
        for ($y=8; $y -lt $rect.bottom; $y+=9) {
            for ($x=8; $x -lt $rect.right; $x+=9) {
                $v = $frame.GetPixel($x,$y)
                if ($v.R -ge 26 -and $v.R -le 60 -and $v.G -ge 196 -and $v.G -le 230 -and
                    $v.B -ge 124 -and $v.B -le 158) {
                    if ($x -lt $lo) { $lo = $x }
                    if ($x -gt $hi) { $hi = $x }
                    if ($y -lt $top) { $top = $y }
                    if ($y -gt $bottom) { $bottom = $y }
                    $count++
                }
            }
        }
        if ($count -lt 100 -or ($hi-$lo) -lt 140 -or ($bottom-$top) -lt 78) { return }
        $mid = [int](($top+$bottom)/2)
        $start = [int]($lo+0.22*($hi-$lo))
        $end = [int]($lo+0.78*($hi-$lo))
        $changed = 0
        for ($x=$start; $x -lt $end; $x++) {
            $v = $frame.GetPixel($x,$mid)
            if ([math]::Abs($v.R-43) + [math]::Abs($v.G-213) + [math]::Abs($v.B-141) -gt 80) {
                $changed++
            }
        }
        return [pscustomobject]@{ Start=$start; End=$end; Mid=$mid; Width=$rect.right; Height=$rect.bottom;
            GreenSamples=$count; Painted=$changed; Readback=if ($FromDesktop) {'client area'} else {'PrintWindow'} }
    } finally { $surface.Dispose(); $frame.Dispose() }
}

function Wait-Sheet([string]$Stage,[bool]$Ink) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $detail = 'no canvas'
    while ($timer.Elapsed.TotalSeconds -lt 35) {
        Start-Sleep -Milliseconds 330
        $hwnd = Get-DrawingHandle
        if (!$hwnd) { continue }
        foreach ($mode in @($false, $true)) {
            try {
                $stats = Read-SheetPixels $hwnd $mode
            } catch {
                $detail = $_.Exception.GetType().Name
                continue
            }
            if (!$stats) { continue }
            $detail = $stats | ConvertTo-Json -Compress
            $span = $stats.End - $stats.Start
            if (($Ink -and $stats.Painted -ge 0.64*$span) -or
                (!$Ink -and $stats.Painted -lt 0.035*$span)) {
                Write-Host "$Stage $detail"
                return $stats
            }
        }
    }
    throw "Did not confirm $Stage after 35 seconds ($detail)"
}

$script:noticed = $false
$client = [Diagnostics.Process]::Start($info)
try {
    $blank = Wait-Sheet 'Imported synthetic PNG' $false
    $handle = Get-DrawingHandle
    $left = [int]$blank.Start
    $right = [int]$blank.End
    $mid = [int]$blank.Mid
    # Only post to the isolated test window. Do not reposition a global pointer.
    [NativeCanvasProbe]::Send($handle,0x0200,0,$left,$mid)
    [NativeCanvasProbe]::Send($handle,0x0201,1,$left,$mid)
    for ($i=1; $i -le 36; $i++) {
        [NativeCanvasProbe]::Send($handle,0x0200,1,[int]($left+($right-$left)*$i/36),$mid)
        Start-Sleep -Milliseconds 12
    }
    [NativeCanvasProbe]::Send($handle,0x0202,0,$right,$mid)
    [NativeCanvasProbe]::Send($handle,0x0200,0,$right,($mid-24))
    $painted = Wait-Sheet 'Horizontal mouse stroke' $true
    $null = [NativeCanvasProbe]::ShowWindowAsync($handle,6)
    for ($i=0; $i -lt 50 -and ![NativeCanvasProbe]::IsIconic($handle); $i++) {
        Start-Sleep -Milliseconds 100
    }
    if (![NativeCanvasProbe]::IsIconic($handle)) { throw 'Could not minimize the app window' }
    $null = [NativeCanvasProbe]::ShowWindowAsync($handle,9)
    $restored = Wait-Sheet 'Minimized then restored' $true
    if ((Get-FileHash -LiteralPath $source).Hash -cne $before) { throw 'The imported image changed' }
    if (!$client.Responding) { throw 'Application stopped processing events' }
    'Portable preview passed isolated window, import, input and restore checks.'
} finally {
    # This process owns the synthetic sheet and is the only one this job started.
    if (!$client.HasExited) { $client.Kill(); $client.WaitForExit(5000) | Out-Null }
    $client.Dispose()
}
