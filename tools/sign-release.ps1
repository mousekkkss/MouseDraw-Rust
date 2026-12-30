#requires -Version 7.4
# Entry point for the protected Windows signing job. Dot sourcing only loads
# reusable checks for test-release.ps1 and never reads signing credentials.
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:RunRelease = $MyInvocation.InvocationName -ne '.'
. (Join-Path $PSScriptRoot 'update-mousedraw.ps1')
$script:Portable = 'MouseDraw-Rust-Windows-x64-portable.zip'
$script:Setup = 'MouseDraw-Rust-Windows-x64-setup.exe'
$script:ChecksumList = 'SHA256SUMS.txt'
$script:SealedNames = $script:PayloadNames + @($script:Index,$script:Proof)
$script:OutputNames = $script:SealedNames + @($script:ChecksumList)

function Get-MdReleaseSpec([hashtable] $Fields) {
    if (-not $IsWindows -or $Fields.GITHUB_ACTIONS -cne 'true' -or
        $Fields.RUNNER_OS -cne 'Windows' -or $Fields.GITHUB_REPOSITORY -cne $script:Repository -or
        $Fields.GITHUB_REF -cne 'refs/heads/main' -or
        $Fields.MD_COMMIT -cnotmatch '\A[0-9a-f]{40}\z' -or $Fields.GITHUB_SHA -cne $Fields.MD_COMMIT) {
        throw 'The signing job must run on the main branch and the approved commit.'
    }
    $number = [string]$Fields.MD_VERSION
    $null = Get-MdVersion $number
    if ($Fields['MD_TAG'] -and $Fields.MD_TAG -cne "v$number") { throw 'Release tag and Cargo version differ.' }
    if ($Fields.MD_ANDROID_CODE -cnotmatch '\A[1-9][0-9]{0,9}\z' -or [long]$Fields.MD_ANDROID_CODE -gt 2100000000) {
        throw 'Invalid Android version code.'
    }
    foreach ($field in @('MD_ANDROID_CERT_SHA256','MD_WINDOWS_CERT_SHA256','MD_ANDROID_APK_SHA256','MD_WINDOWS_EXE_SHA256')) {
        Assert-MdPin $Fields[$field]
    }
    return @{
        Number = $number; Commit = $Fields.MD_COMMIT
        Code = [long]$Fields.MD_ANDROID_CODE
        AndroidPin = $Fields.MD_ANDROID_CERT_SHA256.ToLowerInvariant()
        WindowsPin = $Fields.MD_WINDOWS_CERT_SHA256.ToLowerInvariant()
        WindowsHash = $Fields.MD_WINDOWS_EXE_SHA256.ToLowerInvariant()
        AndroidHash = $Fields.MD_ANDROID_APK_SHA256.ToLowerInvariant()
    }
}

function Assert-MdContents([string] $Folder, [string[]] $Expected) {
    Assert-MdPath $Folder -Directory
    $items = [IO.Directory]::GetFileSystemEntries($Folder)
    if ($items.Length -ne $Expected.Count) { throw 'Unexpected number of files in the release directory.' }
    foreach ($item in $items) {
        Assert-MdPath $item
        if ($Expected -cnotcontains [IO.Path]::GetFileName($item)) { throw 'Unexpected release entry.' }
        $length = [IO.FileInfo]::new($item).Length
        if ($length -lt 1 -or $length -ge 2GB) { throw 'Release file size out of bounds.' }
    }
}

function Assert-MdBuildBytes([string] $Folder, [hashtable] $Spec) {
    Assert-MdContents $Folder @($script:Exe,$script:Apk)
    if ((Get-MdHash ([IO.Path]::Combine($Folder,$script:Exe))) -cne $Spec.WindowsHash) {
        throw 'Unsigned EXE differs from the verified Windows build job.'
    }
    if ((Get-MdHash ([IO.Path]::Combine($Folder,$script:Apk))) -cne $Spec.AndroidHash) {
        throw 'APK differs from the verified Android signing job.'
    }
}

function Assert-MdIncoming([string] $Folder, [hashtable] $Spec) {
    Assert-MdBuildBytes $Folder $Spec
    $program = [IO.Path]::Combine($Folder,$script:Exe)
    Assert-MdWindowsPe -File $program -Version $Spec.Number
    $auth = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $program
    if ($auth.Status -ne 'NotSigned' -or $null -ne $auth.SignerCertificate) {
        throw 'Expected a fresh, unsigned official executable.'
    }
}

function Get-MdReleaseTools {
    $programs = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
    $iscc = [IO.Path]::Combine($programs,'Inno Setup 6','ISCC.exe')
    $kits = [IO.Path]::Combine($programs,'Windows Kits','10','bin')
    Assert-MdPath $iscc
    Assert-MdPath $kits -Directory
    $versions = foreach ($path in [IO.Directory]::GetDirectories($kits)) {
        $name = [IO.Path]::GetFileName($path)
        if ($name -cmatch '\A[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+\z' -and
            [IO.File]::Exists([IO.Path]::Combine($path,'x64','signtool.exe'))) { [version]$name }
    }
    $version = $versions | Sort-Object -Descending | Select-Object -First 1
    if (-not $version) { throw 'Windows SDK x64 SignTool is required.' }
    $signtool = [IO.Path]::Combine($kits,$version.ToString(),'x64','signtool.exe')
    Assert-MdPath $signtool
    return @{ Iscc = $iscc; SignTool = $signtool }
}

function New-MdProcessInfo([string] $Program, [string[]] $Arguments) {
    $options = [Diagnostics.ProcessStartInfo]::new($Program)
    $options.CreateNoWindow = $true
    $options.UseShellExecute = $false
    $options.WorkingDirectory = [IO.Path]::GetDirectoryName($Program)
    $options.RedirectStandardError = $true
    $options.RedirectStandardOutput = $true
    # Do not propagate credentials, GitHub tokens, PowerShell profiles,
    # inherited command paths or user-specific tool override variables.
    $options.Environment.Clear()
    foreach ($key in @('SYSTEMROOT','WINDIR','SYSTEMDRIVE','ProgramFiles','ProgramFiles(x86)','ProgramW6432',
        'ProgramData','CommonProgramFiles','CommonProgramFiles(x86)','USERPROFILE','APPDATA','LOCALAPPDATA',
        'PROCESSOR_ARCHITECTURE','NUMBER_OF_PROCESSORS','TEMP','TMP')) {
        $value = [Environment]::GetEnvironmentVariable($key)
        if ($value) { $options.Environment[$key] = $value }
    }
    $options.Environment['PATH'] = [Environment]::SystemDirectory
    foreach ($part in $Arguments) { $options.ArgumentList.Add($part) }
    return $options
}

function Invoke-MdReleaseTool([string] $Program, [string[]] $Arguments, [string] $Operation) {
    Assert-MdPath $Program
    $process = [Diagnostics.Process]::new()
    try {
        $process.StartInfo = New-MdProcessInfo $Program $Arguments
        if (-not $process.Start()) { throw "Could not start $Operation." }
        $normal = $process.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
        $errors = $process.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
        $process.WaitForExit()
        $null = $normal.GetAwaiter().GetResult()
        $null = $errors.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw "$Operation failed or produced warnings (code $($process.ExitCode))." }
    } finally { $process.Dispose() }
}

function New-MdInstaller([string] $Compiler, [string] $Folder, [string] $Number) {
    $null = Get-MdVersion $Number
    $source = [IO.Path]::Combine($Folder,$script:Exe)
    $installer = [IO.Path]::Combine($Folder,$script:Setup)
    $recipe = [IO.Path]::Combine($PSScriptRoot,'production.iss')
    Assert-MdPath $recipe
    Assert-MdPath $source
    if ([IO.Path]::Exists($installer)) { throw 'Setup output already exists.' }
    $read = [IO.File]::OpenRead($source)
    try {
        Invoke-MdReleaseTool $Compiler @('/Q',"/DAppVersion=$Number","/DPayloadFile=$source",
            "/DReleasePath=$Folder",$recipe) 'Inno Setup'
    } finally { $read.Dispose() }
    Assert-MdPath $installer
}

function New-MdPortable([string] $Folder) {
    $source = [IO.Path]::Combine($Folder,$script:Exe)
    Assert-MdPath $source
    $zip = [IO.Compression.ZipFile]::Open([IO.Path]::Combine($Folder,$script:Portable),[IO.Compression.ZipArchiveMode]::Create)
    try {
        $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $zip,$source,$script:Exe,[IO.Compression.CompressionLevel]::Optimal)
    } finally { $zip.Dispose() }
}

function Assert-MdPortable([string] $Folder) {
    $source = [IO.Path]::Combine($Folder,$script:Exe)
    $path = [IO.Path]::Combine($Folder,$script:Portable)
    Assert-MdPath $source
    Assert-MdPath $path
    $zip = [IO.Compression.ZipFile]::OpenRead($path)
    try {
        if ($zip.Entries.Count -ne 1 -or $zip.Entries[0].FullName -cne $script:Exe -or
            $zip.Entries[0].Length -ne [IO.FileInfo]::new($source).Length) { throw 'Unexpected portable ZIP layout.' }
        $stream = $zip.Entries[0].Open()
        try { $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) }
        finally { $stream.Dispose() }
        if ($digest -ine (Get-MdHash $source)) { throw 'Portable ZIP program differs from the signed EXE.' }
    } finally { $zip.Dispose() }
}

# Manifest and checksums

function Write-MdNewFile([string] $File, [byte[]] $Bytes) {
    Assert-MdPath ([IO.Path]::GetDirectoryName($File)) -Directory
    $disk = [IO.File]::Open($File,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try {
        $disk.Write($Bytes,0,$Bytes.Length)
        $disk.Flush($true)
    } finally { $disk.Dispose() }
}

function Get-MdFileRecords([string] $Folder) {
    foreach ($name in $script:PayloadNames) {
        $path = [IO.Path]::Combine($Folder,$name)
        $hash = Get-MdHash $path
        [ordered]@{ name = $name; size = [IO.FileInfo]::new($path).Length; sha256 = $hash }
    }
}

function Get-MdIndexBytes([string] $Folder, [hashtable] $Spec) {
    $files = @(Get-MdFileRecords $Folder)
    $body = [ordered]@{
        schema = 1; version = $Spec.Number; androidCode = $Spec.Code; commit = $Spec.Commit
        androidPackage = $script:AppId; androidCert = $Spec.AndroidPin; files = $files
    }
    $json = ConvertTo-Json -InputObject $body -Compress -Depth 6
    return ,([Text.UTF8Encoding]::new($false,$true).GetBytes($json))
}

function Assert-MdIndex([string] $Folder, [hashtable] $Spec, [byte[]] $Bytes) {
    if (-not $Bytes.Length -or $Bytes.Length -gt 64KB) { throw 'Invalid manifest length.' }
    $release = @{ Tag = "v$($Spec.Number)"; Files = @{} }
    foreach ($name in $script:PayloadNames) {
        $release.Files[$name] = [IO.FileInfo]::new([IO.Path]::Combine($Folder,$name)).Length
    }
    $row = Read-MdManifest $Bytes $release
    if ($row.Commit -cne $Spec.Commit -or $row.Code -ne $Spec.Code -or
        $row.AndroidCert -cne $Spec.AndroidPin -or $row.Files[$script:Apk].Hash -cne $Spec.AndroidHash) {
        throw 'Manifest identity or Android signing job does not match.'
    }
    foreach ($name in $script:PayloadNames) {
        Assert-MdPayload ([IO.Path]::Combine($Folder,$name)) $row.Files[$name]
    }
}

function Get-MdChecksumBytes([string] $Folder) {
    $lines = foreach ($name in $script:SealedNames) {
        $hash = Get-MdHash ([IO.Path]::Combine($Folder,$name))
        "$hash  $name"
    }
    return ,([Text.Encoding]::ASCII.GetBytes(($lines -join "`n") + "`n"))
}

function Assert-MdChecksums([string] $Folder) {
    $expected = Get-MdChecksumBytes $Folder
    $path = [IO.Path]::Combine($Folder,$script:ChecksumList)
    if ([IO.FileInfo]::new($path).Length -ne $expected.Length -or
        (Get-MdHash $path) -ine [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($expected))) {
        throw 'Release checksum file differs from final bytes.'
    }
}

function New-MdProof([byte[]] $Body, [Security.Cryptography.X509Certificates.X509Certificate2] $Leaf) {
    $inputData = [Security.Cryptography.Pkcs.ContentInfo]::new($Body)
    $cms = [Security.Cryptography.Pkcs.SignedCms]::new($inputData,$true)
    $signer = [Security.Cryptography.Pkcs.CmsSigner]::new($Leaf)
    $signer.DigestAlgorithm = [Security.Cryptography.Oid]::new($script:Sha256Oid)
    $signer.IncludeOption = 'ExcludeRoot'
    $cms.ComputeSignature($signer,$true)
    return ,$cms.Encode()
}

function Assert-MdSignedArtifact([string] $Tool, [string] $File, [string] $Pin) {
    Assert-MdPath $File
    # /tw reports a missing timestamp as a warning. Every non-zero exit,
    # including SignTool's warning exit code, is fatal.
    Invoke-MdReleaseTool $Tool @('verify','/q','/pa','/all','/tw',$File) 'SignTool verification'
    $signature = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $File
    Assert-MdAuthenticode $signature $Pin
    if ($null -eq $signature.TimeStamperCertificate) { throw 'No verified Authenticode timestamp.' }
}

function Assert-MdDistribution([string] $Folder, [hashtable] $Spec, [hashtable] $Tools) {
    Assert-MdContents $Folder $script:OutputNames
    $exePath = [IO.Path]::Combine($Folder,$script:Exe)
    $setupPath = [IO.Path]::Combine($Folder,$script:Setup)
    Assert-MdSignedArtifact $Tools.SignTool $exePath $Spec.WindowsPin
    Assert-MdSignedArtifact $Tools.SignTool $setupPath $Spec.WindowsPin
    if ((Get-MdWindowsIdentity $exePath $Spec.WindowsPin) -ne (Get-MdVersion $Spec.Number)) {
        throw 'Final executable version mismatch.'
    }
    Assert-MdPortable $Folder
    $bodyFile = [IO.Path]::Combine($Folder,$script:Index)
    $proofFile = [IO.Path]::Combine($Folder,$script:Proof)
    if ([IO.FileInfo]::new($bodyFile).Length -gt 64KB -or [IO.FileInfo]::new($proofFile).Length -gt 256KB) {
        throw 'Manifest or CMS is too large for the updater.'
    }
    $body = [IO.File]::ReadAllBytes($bodyFile)
    Assert-MdSignature $body ([IO.File]::ReadAllBytes($proofFile)) $Spec.WindowsPin
    Assert-MdIndex $Folder $Spec $body
    Assert-MdChecksums $Folder
}

# Private key handling

function Assert-MdOwnEntry($Certificates, [string] $Pin, [string] $Marker) {
    if ($Certificates.Count -ne 1 -or $Certificates[0].FriendlyName -cne $Marker -or
        -not $Certificates[0].HasPrivateKey -or
        $Certificates[0].GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256) -ine $Pin) {
        throw 'Unexpected store entry. Refusing to use or remove this certificate.'
    }
}

function Get-MdSignArguments([string] $Thumb, [string] $File) {
    if ($Thumb -cnotmatch '\A[A-F0-9]{40}\z') { throw 'Invalid certificate store selector.' }
    # /sha1 is only the Windows store lookup key. Independent SHA-256
    # certificate pins, /fd and /td are enforced separately.
    return @('sign','/q','/s','My','/sha1',$Thumb,'/fd','SHA256',
        '/tr','http://timestamp.digicert.com','/td','SHA256',$File)
}

function Set-MdFileSignature(
    [string] $Tool, [string] $File, [byte[]] $Bag, [Security.SecureString] $Pass,
    [string] $Thumb, [string] $Pin, [string] $ExpectedHash
) {
    Assert-MdPath $File -Writable
    $arguments = Get-MdSignArguments $Thumb $File
    $marker = "MouseDraw temporary $([guid]::NewGuid().ToString('N'))"
    $store = [Security.Cryptography.X509Certificates.X509Store]::new('My','CurrentUser')
    $leaf = $null
    $added = $false
    try {
        $store.Open([Security.Cryptography.X509Certificates.OpenFlags]::ReadWrite)
        if ($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count -ne 0) {
            throw 'The certificate was already present. No store changes were made.'
        }
        # The ephemeral preflight already checked the only private signer.
        # Do not enable Exportable, PersistKeySet, machine keys or root imports.
        try {
            $leaf = [Security.Cryptography.X509Certificates.X509Certificate2]::new(
                $Bag,$Pass,[Security.Cryptography.X509Certificates.X509KeyStorageFlags]::UserKeySet)
        } catch { throw 'Could not load the temporary Windows signing certificate.' }
        if (-not $leaf.HasPrivateKey -or $leaf.Thumbprint -cne $Thumb -or
            $leaf.GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256) -ine $Pin) {
            throw 'Unexpected private signer in the release credentials.'
        }
        $leaf.FriendlyName = $marker
        if ($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count -ne 0) {
            throw 'Certificate store changed during preflight.'
        }
        $store.Add($leaf)
        $added = $true
        $records = $store.Certificates.Find('FindByThumbprint',$Thumb,$false)
        try { Assert-MdOwnEntry $records $Pin $marker }
        finally { foreach ($item in $records) { $item.Dispose() } }
        if ((Get-MdHash $File) -cne $ExpectedHash) { throw 'Release input changed before signing.' }
        Invoke-MdReleaseTool $Tool $arguments 'SHA-256 Authenticode signing and RFC 3161 timestamp'
    } finally {
        try {
            if ($added) {
                $ours = $store.Certificates.Find('FindByThumbprint',$Thumb,$false)
                try { Assert-MdOwnEntry $ours $Pin $marker }
                finally { foreach ($item in $ours) { $item.Dispose() } }
                # A validated 40-hex identifier, never a wildcard or a subject.
                Remove-Item -Path "Cert:\CurrentUser\My\$Thumb" -DeleteKey -Confirm:$false -ErrorAction Stop
                if ($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count -ne 0) {
                    throw 'The temporary signing entry was not removed.'
                }
            }
        } finally {
            $store.Dispose()
            if ($leaf) { $leaf.Dispose() }
        }
    }
    Assert-MdSignedArtifact $Tool $File $Pin
}

function Publish-MdStage([string] $Folder, [string] $Destination) {
    Assert-MdContents $Folder $script:OutputNames
    if ([IO.Path]::GetDirectoryName($Folder) -cne [IO.Path]::GetDirectoryName($Destination) -or
        [IO.Path]::GetFileName($Destination) -cne 'dist' -or [IO.Path]::Exists($Destination)) {
        throw 'The output must be a new dist directory beside the staging area.'
    }
    [IO.Directory]::Move($Folder,$Destination)
}

function Invoke-MdProduction {
    $specFields = @{}
    foreach ($key in @('GITHUB_ACTIONS','RUNNER_OS','GITHUB_REPOSITORY','GITHUB_REF','GITHUB_SHA',
            'MD_VERSION','MD_TAG','MD_COMMIT','MD_ANDROID_CODE','MD_ANDROID_CERT_SHA256',
            'MD_WINDOWS_CERT_SHA256','MD_WINDOWS_EXE_SHA256','MD_ANDROID_APK_SHA256')) {
        $specFields[$key] = [Environment]::GetEnvironmentVariable($key)
    }
    $spec = Get-MdReleaseSpec $specFields
    $root = [IO.Path]::GetFullPath($PWD.ProviderPath)
    if ($root -ine [IO.Path]::GetDirectoryName($PSScriptRoot) -or $root -ine $env:GITHUB_WORKSPACE) {
        throw 'Run from the checked-out repository root.'
    }
    $encoded = [Environment]::GetEnvironmentVariable('MD_WINDOWS_PFX_BASE64')
    $password = [Environment]::GetEnvironmentVariable('MD_WINDOWS_PFX_PASSWORD')
    [Environment]::SetEnvironmentVariable('MD_WINDOWS_PFX_BASE64',$null)
    [Environment]::SetEnvironmentVariable('MD_WINDOWS_PFX_PASSWORD',$null)
    if (-not $encoded -or $encoded.Length -gt 2MB -or -not $password -or $password.Length -gt 4096) {
        throw 'Missing or invalid protected signing credentials.'
    }
    $source = [IO.Path]::Combine($root,'incoming')
    $destination = [IO.Path]::Combine($root,'dist')
    if ([IO.Path]::Exists($destination)) { throw 'Refusing to replace an existing dist directory.' }
    Assert-MdIncoming $source $spec
    $tools = Get-MdReleaseTools
    $stage = [IO.Path]::Combine($root,".md-release-$([guid]::NewGuid().ToString('N'))")
    $created = $false
    $bag = $null
    $secure = [Security.SecureString]::new()
    $probe = [Security.Cryptography.X509Certificates.X509Certificate2Collection]::new()
    try {
        try {
            $bag = [Convert]::FromBase64String($encoded)
            $encoded = $null
            for ($i = 0; $i -lt $password.Length; $i++) { $secure.AppendChar($password[$i]) }
            $secure.MakeReadOnly()
            $probe.Import($bag,$password,[Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet)
            $password = $null
        } catch { throw 'The protected signing bundle could not be decoded.' }
        $private = @($probe | Where-Object { $_.HasPrivateKey })
        if ($private.Count -ne 1) { throw 'Expected exactly one private release signer.' }
        $leaf = $private[0]
        Assert-MdCertificate $leaf $spec.WindowsPin $probe
        $thumb = $leaf.Thumbprint
        if ([IO.Path]::Exists($stage)) { throw 'Staging directory conflict.' }
        $null = [IO.Directory]::CreateDirectory($stage)
        $created = $true
        Assert-MdPath $stage -Directory
        foreach ($name in @($script:Exe,$script:Apk)) {
            [IO.File]::Copy([IO.Path]::Combine($source,$name),[IO.Path]::Combine($stage,$name),$false)
        }
        Assert-MdIncoming $stage $spec
        $exePath = [IO.Path]::Combine($stage,$script:Exe)
        $setupPath = [IO.Path]::Combine($stage,$script:Setup)
        Set-MdFileSignature $tools.SignTool $exePath $bag $secure $thumb $spec.WindowsPin $spec.WindowsHash
        $signed = Get-MdHash $exePath
        New-MdPortable $stage
        New-MdInstaller $tools.Iscc $stage $spec.Number
        Set-MdFileSignature $tools.SignTool $setupPath $bag $secure $thumb $spec.WindowsPin (Get-MdHash $setupPath)
        if ((Get-MdHash $exePath) -cne $signed) { throw 'The signed EXE changed during packaging.' }
        Assert-MdContents $stage $script:PayloadNames
        Assert-MdPortable $stage
        $body = Get-MdIndexBytes $stage $spec
        Assert-MdIndex $stage $spec $body
        $signatureBytes = New-MdProof $body $leaf
        Assert-MdSignature $body $signatureBytes $spec.WindowsPin
        Write-MdNewFile ([IO.Path]::Combine($stage,$script:Index)) $body
        Write-MdNewFile ([IO.Path]::Combine($stage,$script:Proof)) $signatureBytes
        Write-MdNewFile ([IO.Path]::Combine($stage,$script:ChecksumList)) (Get-MdChecksumBytes $stage)
        Assert-MdDistribution $stage $spec $tools
        Publish-MdStage $stage $destination
        $created = $false
    } finally {
        $encoded = $null
        $password = $null
        if ($null -ne $bag) { [Array]::Clear($bag,0,$bag.Length) }
        $secure.Dispose()
        foreach ($item in $probe) { $item.Dispose() }
        if ($created -and [IO.Directory]::Exists($stage)) {
            Assert-MdPath $stage -Directory
            foreach ($name in $script:OutputNames) {
                Remove-MdTemporary ([IO.Path]::Combine($stage,$name))
            }
            [IO.Directory]::Delete($stage,$false)
        }
    }
    Write-Host "Verified seven release files for v$($spec.Number)."
}

if ($script:RunRelease) { Invoke-MdProduction }
