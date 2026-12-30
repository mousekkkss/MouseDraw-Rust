#requires -Version 7.4
# Run on Windows hosted runners, with no release credentials or device.
# Build an installer around plain synthetic bytes. Never sign, run or install it.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Windows required.' }
foreach ($name in @('sign-release.ps1','test-release.ps1','update-mousedraw.ps1')) {
    $errors = $null
    $tokens = $null
    $null = [Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $PSScriptRoot $name),[ref]$tokens,[ref]$errors)
    if ($errors.Count -ne 0) { throw $errors[0].Message }
}
. (Join-Path $PSScriptRoot 'sign-release.ps1')
function Invoke-MdProduction { throw 'Production entry point forbidden in tests.' }
function New-MdProof { throw 'Signing forbidden in tests.' }
function Set-MdFileSignature { throw 'Certificate store forbidden in tests.' }
function Test-MdSystemChain { throw 'Online checks forbidden in tests.' }
function Assert-MdSignedArtifact { throw 'No real sign tool operation in tests.' }
$script:count = 0
function Confirm-ReleaseTest([bool] $Condition,[string] $Label) {
    if (-not $Condition) { throw "Failed $Label." }
    $script:count++
}
function Confirm-Blocked([scriptblock] $Attempt,[string] $Label) {
    try { $null = & $Attempt }
    catch { $script:count++; return }
    throw "Failed to reject $Label."
}

$program = [Text.Encoding]::UTF8.GetBytes('Non-executable release placeholder')
$android = [Text.Encoding]::UTF8.GetBytes('Synthetic Android package')
$fields = @{
    GITHUB_ACTIONS = 'true'; RUNNER_OS = 'Windows'; GITHUB_REF = 'refs/heads/main'
    GITHUB_REPOSITORY = 'mousekkkss/MouseDraw-Rust'; GITHUB_SHA = 'e' * 40
    MD_VERSION = '2.3.4'; MD_TAG = 'v2.3.4'; MD_COMMIT = 'e' * 40
    MD_ANDROID_CODE = '234'; MD_ANDROID_CERT_SHA256 = 'a' * 64; MD_WINDOWS_CERT_SHA256 = 'b' * 64
    MD_ANDROID_APK_SHA256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($android))
    MD_WINDOWS_EXE_SHA256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($program))
}
$spec = Get-MdReleaseSpec $fields
Confirm-ReleaseTest ($spec.Code -eq 234 -and $spec.Number -ceq '2.3.4') 'valid release'
foreach ($test in @(
    @{ GITHUB_ACTIONS='false' }, @{ RUNNER_OS='Linux' }, @{ GITHUB_REPOSITORY='fork/MouseDraw-Rust' },
    @{ GITHUB_REF='refs/pull/4/merge' }, @{ GITHUB_REF='refs/tags/v2.3.4' }, @{ GITHUB_SHA='d' * 40 },
    @{ MD_TAG='v2.3.3' }, @{ MD_VERSION='2.3.4-rc.1' }, @{ MD_VERSION='2.3.4+build' },
    @{ MD_VERSION='1.02.3' }, @{ MD_VERSION='65536.0.0' }, @{ MD_VERSION='../other' },
    @{ MD_COMMIT='E' * 40; GITHUB_SHA='E' * 40 }, @{ MD_COMMIT='e' * 39; GITHUB_SHA='e' * 39 },
    @{ MD_ANDROID_CODE='0' }, @{ MD_ANDROID_CODE='2100000001' }, @{ MD_ANDROID_CODE='1.0' },
    @{ MD_WINDOWS_CERT_SHA256='b' * 40 }, @{ MD_ANDROID_CERT_SHA256='?' * 64 }, @{ MD_ANDROID_APK_SHA256='' },
    @{ MD_WINDOWS_EXE_SHA256='a' * 63 }
)) {
    $bad = $fields.Clone()
    foreach ($key in $test.Keys) { $bad[$key] = $test[$key] }
    Confirm-Blocked { Get-MdReleaseSpec $bad } 'invalid workflow context'
}
$withoutTag = $fields.Clone()
$withoutTag.Remove('MD_TAG')
Confirm-ReleaseTest ((Get-MdReleaseSpec $withoutTag).Number -ceq $spec.Number) 'optional tag'
$proofArgs = @(Get-MdSignArguments ('A'*40) 'demo.exe')
Confirm-ReleaseTest (($proofArgs -join ' ') -ceq "sign /q /s My /sha1 $('A'*40) /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 demo.exe") 'timestamp and digest arguments'
Confirm-Blocked { Get-MdSignArguments '../another' 'demo.exe' } 'invalid store selector'

# Simulate ownership with records only. No certificate API or store access.
$entry = [pscustomobject]@{ FriendlyName = 'session'; HasPrivateKey = $true; Digest = $spec.WindowsPin }
$entry | Add-Member -MemberType ScriptMethod -Name GetCertHashString -Value {
    param($Algorithm)
    if ($Algorithm.Name -cne 'SHA256') { throw 'Incorrect digest.' }
    return $this.Digest
}
Assert-MdOwnEntry @($entry) $spec.WindowsPin 'session'
Confirm-Blocked { Assert-MdOwnEntry @() $spec.WindowsPin 'session' } 'missing entry'
Confirm-Blocked { Assert-MdOwnEntry @($entry,$entry) $spec.WindowsPin 'session' } 'ambiguous entry'
Confirm-Blocked { Assert-MdOwnEntry @($entry) $spec.AndroidPin 'session' } 'changed certificate'
Confirm-Blocked { Assert-MdOwnEntry @($entry) $spec.WindowsPin 'different' } 'unrelated store entry'
$entry.HasPrivateKey = $false
Confirm-Blocked { Assert-MdOwnEntry @($entry) $spec.WindowsPin 'session' } 'public certificate only'

$tools = Get-MdReleaseTools
$child = New-MdProcessInfo $tools.SignTool $proofArgs
foreach ($key in @('MD_WINDOWS_PFX_BASE64','MD_WINDOWS_PFX_PASSWORD','GITHUB_TOKEN','ACTIONS_RUNTIME_TOKEN','GH_TOKEN')) {
    Confirm-ReleaseTest (-not $child.Environment.ContainsKey($key)) 'minimal child environment'
}
Confirm-ReleaseTest (-not $child.UseShellExecute -and $child.CreateNoWindow) 'no interactive shell'
$recipe = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'production.iss'))
foreach ($directive in @('AppId=MouseDraw.Rust.Official','PrivilegesRequired=lowest','UsePreviousAppDir=no',
        'DefaultDirName={localappdata}\Programs\MouseDraw-Rust','RestartApplications=no','CloseApplications=no')) {
    Confirm-ReleaseTest ($recipe.Contains($directive)) "installer directive $directive"
}
Confirm-ReleaseTest ($recipe -notmatch '(?im)^\s*\[(Run|UninstallRun|InstallDelete|UninstallDelete)\]') 'no launches or deletions'

$root = [IO.Directory]::CreateTempSubdirectory('md-release-check-').FullName
$stage = [IO.Path]::Combine($root,'work folder')
$destination = [IO.Path]::Combine($root,'dist')
$null = [IO.Directory]::CreateDirectory($stage)
$exeFile = [IO.Path]::Combine($stage,$script:Exe)
$apkFile = [IO.Path]::Combine($stage,$script:Apk)
$extra = [IO.Path]::Combine($stage,'unexpected.txt')
try {
    Write-MdNewFile $exeFile $program
    Write-MdNewFile $apkFile $android
    Assert-MdContents $stage @($script:Exe,$script:Apk)
    Assert-MdBuildBytes $stage $spec
    foreach ($key in @('WindowsHash','AndroidHash')) {
        $bad = $spec.Clone()
        $bad[$key] = 'd' * 64
        Confirm-Blocked { Assert-MdBuildBytes $stage $bad } "unverified job artifact $key"
    }
    Confirm-Blocked { Assert-MdIncoming $stage $spec } 'synthetic bytes cannot pass PE preflight'
    Confirm-Blocked { Write-MdNewFile $exeFile $android } 'clobber source'
    Confirm-Blocked { Publish-MdStage $stage $destination } 'partial release'
    New-MdPortable $stage
    Assert-MdPortable $stage
    $copy = $program.Clone()
    $copy[0] = $copy[0] -bxor 1
    [IO.File]::WriteAllBytes($exeFile,$copy)
    Confirm-Blocked { Assert-MdPortable $stage } 'same-length program mismatch'
    [IO.File]::WriteAllBytes($exeFile,$program)
    New-MdInstaller $tools.Iscc $stage $spec.Number
    Confirm-Blocked { New-MdInstaller $tools.Iscc $stage $spec.Number } 'clobber installer'
    Assert-MdContents $stage $script:PayloadNames
    Assert-MdPortable $stage
    $body = Get-MdIndexBytes $stage $spec
    Confirm-ReleaseTest ($body[0] -eq 123) 'UTF-8 bytes without BOM'
    Assert-MdIndex $stage $spec $body
    foreach ($key in @('Commit','AndroidPin','AndroidHash','Code','Number')) {
        $bad = $spec.Clone()
        $bad[$key] = '678'
        Confirm-Blocked { Assert-MdIndex $stage $bad $body } "mismatched manifest field $key"
    }
    $copy = $android.Clone()
    $copy[0] = $copy[0] -bxor 1
    [IO.File]::WriteAllBytes($apkFile,$copy)
    Confirm-Blocked { Assert-MdIndex $stage $spec $body } 'modified APK'
    [IO.File]::WriteAllBytes($apkFile,$android)
    Write-MdNewFile ([IO.Path]::Combine($stage,$script:Index)) $body
    $proofFile = [IO.Path]::Combine($stage,$script:Proof)
    Write-MdNewFile $proofFile ([byte[]]@(1,2,3,4))
    $sums = Get-MdChecksumBytes $stage
    $lines = [Text.Encoding]::ASCII.GetString($sums).TrimEnd().Split("`n")
    Confirm-ReleaseTest ($lines.Length -eq 6) 'checksum count'
    for ($i = 0; $i -lt 6; $i++) {
        $line = $lines[$i]
        Confirm-ReleaseTest ($line -cmatch '\A[0-9a-f]{64}  ' -and $line.Substring(66) -ceq $script:SealedNames[$i]) 'checksum layout'
    }
    Write-MdNewFile ([IO.Path]::Combine($stage,$script:ChecksumList)) $sums
    Assert-MdChecksums $stage
    [IO.File]::AppendAllText($proofFile,'!')
    Confirm-Blocked { Assert-MdChecksums $stage } 'changed signature bytes'
    [IO.File]::WriteAllBytes($proofFile,[byte[]]@(1,2,3,4))
    Write-MdNewFile $extra ([byte[]]@(1))
    Confirm-Blocked { Publish-MdStage $stage $destination } 'unlisted file'
    Remove-MdTemporary $extra
    $null = [IO.Directory]::CreateDirectory($destination)
    Confirm-Blocked { Publish-MdStage $stage $destination } 'destination already present'
    [IO.Directory]::Delete($destination,$false)
    Publish-MdStage $stage $destination
    Assert-MdContents $destination $script:OutputNames
    Assert-MdChecksums $destination
    Write-Host "Passed $script:count offline release checks. Synthetic installer was not run."
} finally {
    foreach ($folder in @($stage,$destination)) {
        if ([IO.Directory]::Exists($folder)) {
            Assert-MdPath $folder -Directory
            foreach ($name in ($script:OutputNames + @('unexpected.txt'))) {
                Remove-MdTemporary ([IO.Path]::Combine($folder,$name))
            }
            [IO.Directory]::Delete($folder,$false)
        }
    }
    [IO.Directory]::Delete($root,$false)
}
