# Manual workflow only. No installed application, desktop snapshot or personal
# input is ever needed. Image data lives in memory on the disposable runner.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
    !$IsWindows -or !$env:RUNNER_TEMP) { throw 'Use the hosted Windows preview workflow' }
$inbox = Join-Path $env:RUNNER_TEMP 'preview'
$root = Join-Path $env:RUNNER_TEMP ("drawing-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$program = Join-Path $root 'MouseDraw-Rust.exe'
$trace = Join-Path $root 'shutdown.txt'
if ($env:PREVIEW_BUILD -ceq 'workspace') {
    $variant = if ($env:HOSTED_CONFIG -ceq 'optimized') { 'release' } else { 'debug' }
    Copy-Item -LiteralPath "target/$variant/MouseDraw-Rust.exe" -Destination $program
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($program))
    try {
        $reader.BaseStream.Position = 60
        $offset = $reader.ReadInt32()
        $reader.BaseStream.Position = $offset + 24 + 72
        Write-Host "Synthetic window $variant stack reserve $($reader.ReadUInt64())"
    } finally { $reader.Dispose() }
} else {
$packed = Join-Path $inbox 'MouseDraw-Rust-Windows-x64-portable.zip'
$checks = Get-Content -LiteralPath (Join-Path $inbox 'Windows-SHA256SUMS.txt')
function Assert-PreviewBytes([string]$Path) {
    $name = [IO.Path]::GetFileName($Path)
    $value = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($checks -cnotcontains "$value  $name") { throw "Unexpected preview hash for $name" }
}
Assert-PreviewBytes $packed
$zip = [IO.Compression.ZipFile]::OpenRead($packed)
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
}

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
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint RegisterClipboardFormatW([MarshalAs(UnmanagedType.LPWStr)] string name);
    [DllImport("user32.dll")] static extern bool OpenClipboard(IntPtr owner);
    [DllImport("user32.dll")] static extern bool CloseClipboard();
    [DllImport("user32.dll")] static extern bool EmptyClipboard();
    [DllImport("user32.dll")] static extern IntPtr SetClipboardData(uint kind, IntPtr data);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalAlloc(uint flags, UIntPtr length);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr handle);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalFree(IntPtr handle);

    // Only on a disposable hosted desktop. Never read clipboard contents.
    public static void PlacePng(IntPtr window, byte[] png) {
        uint format = RegisterClipboardFormatW("PNG");
        if (format == 0 || window == IntPtr.Zero) throw new Exception("No PNG clipboard support");
        IntPtr data = GlobalAlloc(0x42, (UIntPtr)png.Length);
        if (data == IntPtr.Zero) throw new OutOfMemoryException();
        try {
            IntPtr address = GlobalLock(data);
            if (address == IntPtr.Zero) throw new Exception("No clipboard allocation");
            try { Marshal.Copy(png, 0, address, png.Length); }
            finally { GlobalUnlock(data); }
            for (int i = 0; !OpenClipboard(window); i++) {
                if (i >= 25) throw new Exception("Clipboard busy");
                System.Threading.Thread.Sleep(40);
            }
            try {
                if (!EmptyClipboard() || SetClipboardData(format, data) == IntPtr.Zero)
                    throw new Exception("Could not publish synthetic PNG");
                data = IntPtr.Zero;
            } finally { CloseClipboard(); }
        } finally { if (data != IntPtr.Zero) GlobalFree(data); }
    }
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
if ($env:PREVIEW_BUILD -ceq 'workspace') {
    $kit = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/Debuggers/x64'
    Write-Host "Hosted debugging tools $([IO.File]::Exists((Join-Path $kit 'cdb.exe')))"
}
$info.UseShellExecute = $false
$info.ArgumentList.Add($source)
$info.Environment['LOCALAPPDATA'] = $root
$info.Environment['APPDATA'] = $root
$info.Environment.Remove('GH_TOKEN') | Out-Null
$info.Environment.Remove('GITHUB_TOKEN') | Out-Null

function Get-DrawingHandle {
    $client.Refresh()
    if ($client.HasExited) {
        Start-Sleep -Seconds 3
        try {
            $events = Get-WinEvent -FilterHashtable @{ LogName='Application'; Id=1000; StartTime=(Get-Date).AddMinutes(-2) } -ErrorAction Stop
            foreach ($evt in $events) {
                $props = $evt.Properties
                if ($props.Count -ge 7 -and $props[0].Value -ceq 'MouseDraw-Rust.exe' -and
                    $props[3].Value -match '^[A-Za-z0-9._-]+$' -and $props[6].Value -match '^[0-9a-f]{8}$') {
                    Write-Host "Hosted test fault in $($props[3].Value) exception $($props[6].Value)"
                }
            }
        } catch { Write-Host "No hosted application fault record available ($($_.Exception.GetType().Name))" }
        throw "Application exited with $($client.ExitCode)"
    }
    $window = $client.MainWindowHandle
    if (!$window) { return [IntPtr]::Zero }
    $ownerId = [uint32]0
    $thread = [NativeCanvasProbe]::GetWindowThreadProcessId($window,[ref]$ownerId)
    # Process.Refresh can race a temporary startup window's destruction.
    # A vanished handle is never a valid target for input or readback.
    if (!$thread -and !$ownerId) { return [IntPtr]::Zero }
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

# On a synthetic mint sheet, positive taps follow the sides, lower rail
# and endpoints. Negative taps reject diagonals and joins across pen lifts.
function Get-TurnLayout([int]$Left, [int]$Right, [int]$Middle) {
    $span = $Right - $Left
    $r = [int]($span * 0.175)
    if ($r -lt 24) { throw 'Synthetic sheet is too small for the turn probe' }
    return [pscustomobject]@{Left=$Left; Right=$Right; Mid=$Middle; Radius=$r
        Top=$Middle-2*$r; Bottom=$Middle-$r
        First=$Middle+$r; Last=$Middle+2*$r
        Columns=@(0..6 | ForEach-Object { [int]($Left+$span*$_/6) }) }
}

function Get-TurnResult([Drawing.Bitmap]$Frame, $Layout) {
    $positive = 0
    $negative = 0
    $l = $Layout
    $middleY = [int](($l.Top+$l.Bottom)/2)
    $lowY = [int](($l.First+$l.Last)/2)
    function Test-SyntheticMark([int]$X, [int]$Y) {
        for ($dy=-2; $dy -le 2; $dy++) {
            for ($dx=-2; $dx -le 2; $dx++) {
                $c = $Frame.GetPixel(($X+$dx),($Y+$dy))
                if ([math]::Abs($c.R-43)+[math]::Abs($c.G-213)+[math]::Abs($c.B-141) -gt 80) {
                    return $true
                }
            }
        }
        return $false
    }
    foreach ($x in @($l.Left, $l.Right)) {
        if (Test-SyntheticMark $x $middleY) { $positive++ }
        if (Test-SyntheticMark $x ($l.Top+2)) { $positive++ }
    }
    for ($i=0; $i -le 6; $i++) {
        $x = $l.Columns[$i]
        if (Test-SyntheticMark $x ($l.First+2)) { $positive++ }
        if (Test-SyntheticMark $x ($l.Last-2)) { $positive++ }
        if ($i -gt 0 -and $i -lt 6) {
            if (Test-SyntheticMark $x $l.Bottom) { $positive++ }
            if (Test-SyntheticMark $x $l.Top) { $negative++ }
        }
        if ($i -gt 0) {
            if (Test-SyntheticMark ([int](($l.Columns[$i-1]+$x)/2)) $lowY) { $negative++ }
        }
    }
    return [pscustomobject]@{Marked=$positive; Joined=$negative}
}

function Send-PreviewTurns($Layout) {
    $l = $Layout
    if ((Get-DrawingHandle) -ne $handle) { throw 'Preview window changed' }
    [NativeCanvasProbe]::Send($handle,0x0200,0,$l.Left,$l.Top)
    [NativeCanvasProbe]::Send($handle,0x0201,1,$l.Left,$l.Top)
    # A burst with two right-angle turns, then a real up at a distinct point.
    for ($i=1; $i -le 24; $i++) {
        [NativeCanvasProbe]::Send($handle,0x0200,1,$l.Left,[int]($l.Top+$l.Radius*$i/24))
    }
    for ($i=1; $i -le 96; $i++) {
        [NativeCanvasProbe]::Send($handle,0x0200,1,[int]($l.Left+($l.Right-$l.Left)*$i/96),$l.Bottom)
    }
    for ($i=1; $i -le 19; $i++) {
        [NativeCanvasProbe]::Send($handle,0x0200,1,$l.Right,[int]($l.Bottom-$l.Radius*$i/24))
    }
    [NativeCanvasProbe]::Send($handle,0x0202,0,$l.Right,$l.Top)
    foreach ($x in $l.Columns) {
        if ($env:HOSTED_CONFIG -eq 'gapped') {
            Start-Sleep -Milliseconds 230
            if ((Get-DrawingHandle) -ne $handle) { throw 'Preview window changed' }
        }
        [NativeCanvasProbe]::Send($handle,0x0200,0,$x,$l.First)
        [NativeCanvasProbe]::Send($handle,0x0201,1,$x,$l.First)
        for ($i=1; $i -le 4; $i++) {
            [NativeCanvasProbe]::Send($handle,0x0200,1,$x,[int]($l.First+$l.Radius*$i/6))
        }
        [NativeCanvasProbe]::Send($handle,0x0202,0,$x,$l.Last)
    }
    [NativeCanvasProbe]::Send($handle,0x0200,0,10,41)
}

function Read-SheetPixels([IntPtr]$Window,[bool]$FromDesktop,[bool]$Pasted) {
    $baseColor = if ($Pasted) { @(197,50,228) } else { @(43,213,141) }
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
                if ([math]::Abs($v.R-$baseColor[0]) -le 17 -and
                    [math]::Abs($v.G-$baseColor[1]) -le 17 -and [math]::Abs($v.B-$baseColor[2]) -le 17) {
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
            if ([math]::Abs($v.R-$baseColor[0]) + [math]::Abs($v.G-$baseColor[1]) + [math]::Abs($v.B-$baseColor[2]) -gt 80) {
                $changed++
            }
        }
        $turnResult = $null
        if ($script:verifyTurns -and !$Pasted) {
            $turnResult = Get-TurnResult $frame (Get-TurnLayout $start $end $mid)
        }
        return [pscustomobject]@{ Start=$start; End=$end; Mid=$mid; Width=$rect.right; Height=$rect.bottom; Turns=$turnResult;
            GreenSamples=$count; Painted=$changed; Readback=if ($FromDesktop) {'client area'} else {'PrintWindow'} }
    } finally { $surface.Dispose(); $frame.Dispose() }
}

function Wait-Sheet([string]$Stage,[bool]$Ink,[bool]$Pasted=$false) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $detail = 'no canvas'
    while ($timer.Elapsed.TotalSeconds -lt 35) {
        Start-Sleep -Milliseconds 330
        $hwnd = Get-DrawingHandle
        if (!$hwnd) { continue }
        foreach ($mode in @($false, $true)) {
            try {
                $stats = Read-SheetPixels $hwnd $mode $Pasted
            } catch {
                $detail = $_.Exception.GetType().Name
                continue
            }
            if (!$stats) { continue }
            $detail = $stats | ConvertTo-Json -Compress
            if ($stats.Turns -and ($stats.Turns.Marked -ne 23 -or $stats.Turns.Joined -ne 0)) { continue }
            $span = $stats.End - $stats.Start
            # An intermediate prefix is visible during a long upload. Only
            # the complete line is a valid baseline for undo and reopen.
            if ($stats.Turns -and $Ink -and $stats.Painted -ne $span) { continue }
            if (($Ink -and $stats.Painted -ge 0.64*$span) -or
                (!$Ink -and $stats.Painted -lt 0.035*$span)) {
                Write-Host "$Stage $detail"
                return $stats
            }
        }
    }
    throw "Did not confirm $Stage after 35 seconds ($detail)"
}

function Invoke-PreviewClick([int]$X,[int]$Y) {
    $hwnd = Get-DrawingHandle
    if (!$hwnd -or $hwnd -ne $handle) { throw 'Test window changed' }
    [NativeCanvasProbe]::Send($hwnd,0x0200,0,$X,$Y)
    Start-Sleep -Milliseconds 220
    [NativeCanvasProbe]::Send($hwnd,0x0201,1,$X,$Y)
    Start-Sleep -Milliseconds 130
    [NativeCanvasProbe]::Send($hwnd,0x0202,0,$X,$Y)
    Start-Sleep -Milliseconds 320
}

function Test-PreviewHistory {
    $scale = [NativeCanvasProbe]::GetDpiForWindow($handle) / 96.0
    $width = $restored.Width/$scale
    if ($scale -le 0 -or $width -lt 990) { throw 'Expected the desktop toolbar' }
    # Match the right-docked actions including the separate window controls.
    # Starting at 990 logical pixels the full AI action fits on the titlebar.
    $material = if ($width -ge 1080) { 35 } else { 0 }
    $rightEdge = $width - 102 - 22 - (5 * 35) - 99 - $material - 14
    $x = [int](($rightEdge - 52) * $scale)
    $y = [int](23 * $scale)
    Invoke-PreviewClick $x $y
    [NativeCanvasProbe]::Send($handle,0x0200,0,10,41)
    $clear = Wait-Sheet 'Undo removed the stroke' $false
    if ($clear.GreenSamples -lt 0.96*$blank.GreenSamples) { throw 'Undo did not restore the sheet' }
    Invoke-PreviewClick ([int](($rightEdge - 18) * $scale)) $y
    [NativeCanvasProbe]::Send($handle,0x0200,0,10,41)
    $again = Wait-Sheet 'Redo restored the stroke' $true
    if ($again.Painted -ne $restored.Painted) { throw 'Redo coverage mismatch' }
    # A stable file may still be the previous revision. Click the native
    # Save control and keep the pointer away from the confirmation dialog.
    Invoke-PreviewClick ([int](($rightEdge + 30) * $scale)) $y
    [NativeCanvasProbe]::Send($handle,0x0200,0,10,41)
}

function Wait-PreviewSave([string]$Original = '') {
    # Native command-line files go through the independent import path.
    # The library is the only entry point that takes ownership in place.
    $expected = if ($Original) { 2 } else { 1 }
    # Search only the application data directory created for this job.
    $projects = Join-Path $root 'MouseDraw-Rust/Projects'
    $recovery = Join-Path $root 'MouseDraw-Rust/Recovery'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $stable = 0
    $last = ''
    while ($timer.Elapsed.TotalSeconds -lt 30) {
        Start-Sleep -Milliseconds 400
        if ($client.HasExited) { throw 'Application exited before durable save' }
        if (!(Test-Path -LiteralPath $projects -PathType Container)) { continue }
        $files = @(Get-ChildItem -LiteralPath $projects -Filter '*.mds' -File)
        if ($files.Count -gt $expected) { throw 'Unexpected extra project in isolated library' }
        if ($files.Count -ne $expected) { $stable = 0; continue }
        if ($Original) {
            if ($files.FullName -notcontains $Original) { throw 'The original project disappeared' }
            $files = @($files | Where-Object { $_.FullName -ne $Original })
        }
        if ($files.Count -ne 1 -or $files[0].Length -lt 1024) { $stable = 0; continue }
        if (Test-Path -LiteralPath $recovery -PathType Container) {
            if (@(Get-ChildItem -LiteralPath $recovery -Filter '*.mds' -File).Count) {
                $stable = 0
                continue
            }
        }
        $state = "$($files[0].Length),$($files[0].LastWriteTimeUtc.Ticks)"
        if ($state -ceq $last) { $stable++ } else { $stable = 0 }
        $last = $state
        if ($stable -ge 4) { return $files[0].FullName }
    }
    throw 'No fully saved project with an idle recovery directory'
}

function Close-SavedPreview {
    if (!$client.CloseMainWindow()) { throw 'Close request rejected' }
    if (!$client.WaitForExit(20000)) {
        $client.Refresh()
        $waiting = @($client.Threads | ForEach-Object {
            if ($_.ThreadState -eq 'Wait') { [string]$_.WaitReason } else { [string]$_.ThreadState }
        } | Group-Object | ForEach-Object { "$($_.Name)=$($_.Count)" })
        Write-Host "Native thread states $waiting"
        if (!$client.MainWindowHandle) { throw 'Window closed but process stalled during teardown' }
        $type = [NativeCanvasProbe]::Describe($client.MainWindowHandle)
        Write-Host "Window class $type. Threads $($client.Threads.Count). CPU $($client.TotalProcessorTime)."
        $probe = Read-SheetPixels $client.MainWindowHandle $false $false
        throw "Window stayed open after save. Responding=$($client.Responding) sheet=$($probe | ConvertTo-Json -Compress)"
    }
    if ($client.ExitCode -ne 0) { throw "Unexpected exit $($client.ExitCode)" }
    if (Test-Path -LiteralPath $trace -PathType Leaf) {
        $checkpoints = @(Get-Content -LiteralPath $trace)
        $windows = @($checkpoints | Where-Object { $_ -eq 'run' }).Count
        $releases = @($checkpoints | Where-Object { $_ -eq 'destroyed' }).Count
        if (!$windows -or $windows -ne $releases -or $checkpoints -contains 'missing-destroy') {
            throw 'Missing native destruction acknowledgement'
        }
    }
}

function Test-ImagePaste {
    $scale = [NativeCanvasProbe]::GetDpiForWindow($handle) / 96.0
    if ($scale -le 0 -or $restored.Width/$scale -lt 990) { throw 'Expected desktop menubar' }
    $bitmap = [Drawing.Bitmap]::new(768,432)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $png = [System.IO.MemoryStream]::new()
    try {
        $graphics.Clear([Drawing.Color]::FromArgb(197,50,228))
        $bitmap.Save($png,[Drawing.Imaging.ImageFormat]::Png)
        [NativeCanvasProbe]::PlacePng($handle,$png.ToArray())
    } finally { $graphics.Dispose(); $bitmap.Dispose(); $png.Dispose() }

    # Main menu coordinates in logical pixels are covered independently by
    # the 1024x720 offscreen layout test with a simulated clipboard backend.
    $edit = if ($restored.Width/$scale -gt 1290) { 185 } else { 126 }
    $paste = if ($restored.Height/$scale -gt 690) { 303 } else { 300 }
    Invoke-PreviewClick ($edit*$scale) (23*$scale)
    Invoke-PreviewClick (($edit+65)*$scale) ($paste*$scale)
    [NativeCanvasProbe]::Send($handle,0x0200,0,10,41)
    $result = Wait-Sheet 'Edit menu pasted PNG onto a new layer' $false $true
    if ($result.GreenSamples -lt $blank.GreenSamples*0.94) { throw 'Incomplete pasted plane' }
}

$script:verifyTurns = $false
$script:noticed = $false
$traceNative = $env:HOSTED_CONFIG -in @('trace','verify')
if ($traceNative) {
    . (Join-Path $PSScriptRoot 'inspect-preview-fault.ps1')
    Get-ChildItem -LiteralPath 'target/debug' -File -Filter 'MouseDraw*.pdb' | Copy-Item -Destination $root
}
$client = $null
try {
    if ($traceNative) { Enable-PreviewPageHeap }
    $client = [Diagnostics.Process]::Start($info)
    $blank = Wait-Sheet 'Imported synthetic PNG' $false
    $handle = Get-DrawingHandle
    $left = [int]$blank.Start
    $right = [int]$blank.End
    $mid = [int]$blank.Mid
    if ($env:PREVIEW_BUILD -ceq 'workspace' -and $env:TEST_HISTORY_RELOAD -eq 'true') {
        if ($traceNative) { Start-PreviewTrace }
        $script:verifyTurns = $true
        $timer = [Diagnostics.Stopwatch]::StartNew()
        Send-PreviewTurns (Get-TurnLayout $left $right $mid)
        if ($env:HOSTED_CONFIG -eq 'still') { Start-Sleep -Seconds 4 }
        $blank = Wait-Sheet 'Two turns, seven lifts, distinct release positions' $false
        Write-Host "Synthetic burst observed after $($timer.ElapsedMilliseconds) ms including the readback poll"
    }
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
    if ($env:TEST_HISTORY_RELOAD -eq 'true') {
        Test-PreviewHistory
        $project = Wait-PreviewSave
        $originalId = $client.Id
        Write-Host 'Saved one project. Closing the preview window'
        Close-SavedPreview
        $sourceStamp = (Get-FileHash -LiteralPath $project -Algorithm SHA256).Hash
        $info.ArgumentList.Clear()
        $info.ArgumentList.Add($project)
        $old = $client
        $client = [Diagnostics.Process]::Start($info)
        $old.Dispose()
        if ($client.Id -eq $originalId) { throw 'Expected a fresh process' }
        $restored = Wait-Sheet 'Fresh process opened the saved MDS' $true
        $handle = Get-DrawingHandle
        if ($restored.Painted -ne $painted.Painted) { throw 'Saved stroke coverage changed' }
        $owned = Wait-PreviewSave $project
        if ($owned -eq $project -or (Get-FileHash -LiteralPath $project -Algorithm SHA256).Hash -cne $sourceStamp) {
            throw 'Command-line import must preserve the selected MDS unchanged'
        }
        $beforePaste = (Get-FileHash -LiteralPath $owned -Algorithm SHA256).Hash
        Write-Host 'Verified independent imported MDS and unchanged source'
    }
    if ($env:TEST_IMAGE_EXCHANGE -eq 'true') { Test-ImagePaste }
    if ($env:TEST_HISTORY_RELOAD -eq 'true' -and $env:TEST_IMAGE_EXCHANGE -eq 'true') {
        if ((Wait-PreviewSave $project) -ne $owned) { throw 'Paste changed the active project path' }
        if ((Get-FileHash -LiteralPath $project -Algorithm SHA256).Hash -cne $sourceStamp) {
            throw 'Second-session edits changed the source MDS'
        }
    }
    if ((Get-FileHash -LiteralPath $source).Hash -cne $before) { throw 'The imported image changed' }
    if (!$client.Responding) { throw 'Application stopped processing events' }
    if ($env:TEST_HISTORY_RELOAD -eq 'true') {
        Close-SavedPreview
        if ((Get-FileHash -LiteralPath $project -Algorithm SHA256).Hash -cne $sourceStamp) {
            throw 'Closing the import wrote to the original project'
        }
        if ($env:TEST_IMAGE_EXCHANGE -eq 'true' -and
            (Get-FileHash -LiteralPath $owned -Algorithm SHA256).Hash -ceq $beforePaste) {
            throw 'Clipboard changes did not reach the second saved project'
        }
        Write-Host 'Both processes exited normally. Verified both saved files after shutdown.'
    }
    'Portable preview passed isolated window, import, input and restore checks.'
} finally {
    if (Test-Path -LiteralPath $trace -PathType Leaf) {
        Write-Host ('Shutdown checkpoints ' + ((Get-Content -LiteralPath $trace) -join ' '))
    }
    # This process owns the synthetic sheet and is the only one this job started.
    if ($client -and !$client.HasExited) { $client.Kill(); $client.WaitForExit(5000) | Out-Null }
    if ($traceNative) { Stop-PreviewTrace }
    if ($client) { $client.Dispose() }
}
