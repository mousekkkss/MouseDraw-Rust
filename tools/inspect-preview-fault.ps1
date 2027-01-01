# Developer diagnostic for the one synthetic process launched by
# test-preview-window.ps1 on a disposable GitHub Windows machine.
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
    $env:PREVIEW_BUILD -cne 'workspace' -or !$IsWindows -or !$env:RUNNER_TEMP -or
    $root -notlike "$env:RUNNER_TEMP\drawing-*" -or
    $program -cne (Join-Path $root 'MouseDraw-Rust.exe')) {
    throw 'A private hosted preview is required'
}
$nativeLog = Join-Path $root 'native.txt'
$nativeCommands = Join-Path $root 'drawing.cdb'
$gflags = Join-Path $kit 'gflags.exe'
$script:drawingDebugger = $null
$script:verifiedHeap = $false

function Enable-PreviewPageHeap {
    if ($env:HOSTED_CONFIG -cne 'verify') { return }
    & $gflags /p /enable MouseDraw-Rust.exe /full
    if ($LASTEXITCODE) { throw 'PageHeap was unavailable' }
    $script:verifiedHeap = $true
}

function Start-PreviewTrace {
    if ($client.HasExited -or $client.MainModule.FileName -ine $program -or
        (Get-DrawingHandle) -ne $handle) { throw 'The synthetic window changed' }
    $commands = @(
        'sxe -c ".echo MD_ACCESS;kn 28;.echo MD_END;gn" -c2 ".echo MD_FINAL;kn 28;.echo MD_END;q" av'
        'sxe -c ".echo MD_HEAP;kn 28;.echo MD_END;q" 0xc0000374'
        'sxe -c ".echo MD_CALLBACK;kn 28;.echo MD_END;q" 0xc000041d'
        'sxe -c ".echo MD_ABORT;kn 28;.echo MD_END;q" 0xc0000409'
        'sxe -c ".echo MD_BREAK;kn 28;.echo MD_END;q" bpe'
        '.echo MD_READY'
        'g'
    )
    [IO.File]::WriteAllLines($nativeCommands, $commands, [Text.Encoding]::ASCII)
    $dbg = [Diagnostics.ProcessStartInfo]::new((Join-Path $kit 'cdb.exe'))
    $dbg.UseShellExecute = $false
    $dbg.WorkingDirectory = $root
    $dbg.RedirectStandardOutput = $true
    $dbg.RedirectStandardError = $true
    foreach ($arg in @('-sins','-y',$root,'-G','-logo',$nativeLog,'-cf',$nativeCommands,'-p',"$($client.Id)")) {
        $dbg.ArgumentList.Add($arg)
    }
    $script:drawingDebugger = [Diagnostics.Process]::Start($dbg)
    $script:outText = $script:drawingDebugger.StandardOutput.ReadToEndAsync()
    $script:errText = $script:drawingDebugger.StandardError.ReadToEndAsync()
    for ($i=0; $i -lt 120; $i++) {
        if ($script:drawingDebugger.HasExited) { break }
        Start-Sleep -Milliseconds 150
        if ((Test-Path -LiteralPath $nativeLog) -and
            (Select-String -LiteralPath $nativeLog -Pattern '^MD_READY\s*$' -Quiet)) {
            Write-Host 'Watching the synthetic process for a native exception'
            return
        }
    }
    throw 'Native tracing did not become ready'
}

function Stop-PreviewTrace {
    if ($script:verifiedHeap) {
        & $gflags /p /disable MouseDraw-Rust.exe
    }
    $dbg = $script:drawingDebugger
    if (!$dbg) { return }
    if (!$dbg.WaitForExit(3500)) { $dbg.Kill(); $null = $dbg.WaitForExit(2000) }
    $dbg.Dispose()
    if (!(Test-Path -LiteralPath $nativeLog)) { return }
    $printing = $false
    $rows = 0
    # Keep only diagnostic markers and function names. No registers,
    # absolute addresses, raw log or memory dump leave the runner.
    foreach ($line in Get-Content -LiteralPath $nativeLog) {
        if ($line -match '^MD_(ACCESS|FINAL|HEAP|CALLBACK|ABORT|BREAK|READY|END)\s*$') {
            $printing = $matches[1] -notin @('END','READY')
            Write-Host $line
        } elseif ($printing -and $line -match '^\s*[A-Fa-f0-9]{2}\s+\S+\s+\S+\s+(.+)$') {
            $site = ($matches[1] -split ' \[')[0].Trim()
            if ($site -match '^[a-zA-Z_][a-zA-Z0-9_.]*[!+]') {
                Write-Host $site.Substring(0,[Math]::Min(200,$site.Length))
            }
        } elseif ($line -match 'Syntax error|Unable to initialize target|Could not attach') {
            Write-Host 'Debugger setup error'
        }
        if (++$rows -gt 2000) { break }
    }
}
