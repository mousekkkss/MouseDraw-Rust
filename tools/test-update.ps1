#requires -Version 7.4
# Offline, Windows only. No installed app, emulator, ADB, secret or trust-store write.
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Run the offline updater tests on Windows.' }
. (Join-Path $PSScriptRoot 'update-mousedraw.ps1')
$script:checks = 0
function Confirm-Test([bool] $Condition, [string] $Label) {
    if (-not $Condition) { throw "FAILED $Label" }
    $script:checks++
}
function Confirm-Refused([scriptblock] $Attempt, [string] $Label, [string] $Pattern = '.') {
    try { $null = & $Attempt }
    catch {
        if ($_.Exception.Message -notmatch $Pattern) { throw "Unexpected failure for $Label - $($_.Exception.Message)" }
        $script:checks++
        return
    }
    throw "FAILED, should have refused $Label"
}
function Convert-TestBytes([string] $Text) { return ,([Text.Encoding]::UTF8.GetBytes($Text)) }
function Convert-TestJson($Data) { return Convert-TestBytes (ConvertTo-Json -InputObject $Data -Depth 10 -Compress) }
function Get-TestHash([byte[]] $Data) {
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Data)).ToLowerInvariant()
}
function Confirm-TestReadLocked([string] $Path) {
    $share = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
    $writer = $null
    try { $writer = [IO.File]::Open($Path,[IO.FileMode]::Open,[IO.FileAccess]::Write,$share) }
    catch [IO.IOException] { $script:checks++; return }
    finally { if ($writer) { $writer.Dispose() } }
    throw 'Staged payload or old file still writable while being verified.'
}

# Default-deny external interfaces. Specific scenarios below provide responses.
function Invoke-MdTool { throw 'Offline test cannot start external programs.' }
function Receive-MdBytes { throw 'Offline test cannot access a network.' }
function Assert-MdClosed { if ($script:running) { throw '应用正在运行' } }
$script:running = $false
$script:pin = 'a' * 64
$script:androidPin = 'b' * 64
$script:loaded = Convert-TestBytes 'synthetic release bytes'
$script:installed = Convert-TestBytes 'previous synthetic release'
$script:payloadHash = Get-TestHash $script:loaded
$script:newVersion = '2.0.0'

function New-TestManifest {
    $items = foreach ($name in $script:PayloadNames) {
        @{ name = $name; size = $script:loaded.Length; sha256 = $script:payloadHash }
    }
    return [ordered]@{
        schema = 1; version = $script:newVersion; androidCode = 200; commit = 'd' * 40
        androidPackage = $script:AppId; androidCert = $script:androidPin; files = $items
    }
}
$script:body = Convert-TestJson (New-TestManifest)
function New-TestRelease {
    $entries = foreach ($name in ($script:PayloadNames + @($script:Index,$script:Proof))) {
        $size = if ($name -ceq $script:Index) { $script:body.Length } elseif ($name -ceq $script:Proof) { 17 } else { $script:loaded.Length }
        @{ name = $name; state = 'uploaded'; size = $size
            browser_download_url = "https://github.com/$script:Repository/releases/download/v2.0.0/$name" }
    }
    return @{ tag_name = 'v2.0.0'; draft = $false; prerelease = $false; assets = $entries }
}
$script:response = Convert-TestJson (New-TestRelease)
$script:published = Read-MdRelease $script:response ''
$script:record = Read-MdManifest $script:body $script:published
Confirm-Test ($script:record.Files.Count -eq 4 -and $script:record.Code -eq 200) 'valid signed schema'
Confirm-Refused { Read-MdRelease $script:response 'v1.0.0' } 'tag mismatch'
foreach ($bad in @('v1.0.0','2.00.0','65536.0.1','1.2.3-preview','1.2.3/../../next',"1.2.3`n")) {
    Confirm-Refused { Get-MdVersion $bad } 'bad version'
}
foreach ($bad in @('http://release-assets.githubusercontent.com/github-production-release-asset/1/id',
        'https://release-assets.githubusercontent.com.other.invalid/github-production-release-asset/1/id',
        'https://github.com@objects.githubusercontent.com/github-production-release-asset/1/id',
        'https://objects.githubusercontent.com:1234/github-production-release-asset/1/id',
        'https://objects.githubusercontent.com/any/path','/assets/missing')) {
    Confirm-Refused { Assert-MdRedirect ([uri]$bad) } 'redirect outside release assets'
}
Assert-MdRedirect ([uri]'https://release-assets.githubusercontent.com/github-production-release-asset/123/test-id?x=1')
foreach ($mutation in @(
    { $copy.draft = $true }, { $copy.prerelease = $true }, { $copy.assets[0].state = 'open' },
    { $copy.assets[0].browser_download_url = 'https://other.invalid/release' },
    { $copy.assets += $copy.assets[1] }, { $copy.assets[4].size = 65537 }
)) {
    $copy = New-TestRelease
    & $mutation
    Confirm-Refused { Read-MdRelease (Convert-TestJson $copy) '' } 'invalid GitHub release'
}
foreach ($mutation in @(
    { $copy.files[0].sha256 = 'A' * 64 }, { $copy.files[0].size = 1 },
    { $copy.files[1].name = $copy.files[0].name }, { $copy.files[0].name = '..\evil.exe' },
    { $copy.version = '2.1.0' }, { $copy.androidCode = 0 },
    { $copy.files = $copy.files[1..3] }, { $copy.androidPackage = 'studio.mousedraw.preview' },
    { $copy['extra'] = $true }, { $copy.schema = 2 }, { $copy.commit = 'non-hex' }
)) {
    $copy = New-TestManifest
    & $mutation
    Confirm-Refused { Read-MdManifest (Convert-TestJson $copy) $script:published } 'invalid manifest'
}
$duplicate = [Text.Encoding]::UTF8.GetString($script:body).Insert(1,'"schema":1,')
Confirm-Refused { Read-MdManifest (Convert-TestBytes $duplicate) $script:published } 'duplicate schema' '重复'
Confirm-Refused { Read-MdManifest ([byte[]](@(239,187,191) + $script:body)) $script:published } 'BOM' 'BOM'
Confirm-Refused { Get-MdJson ([byte[]]@(255,255)) } 'invalid UTF8'

# Exercise real detached PKCS#7 and exact byte binding with a fresh memory-only key.
function Test-MdCryptography {
    function Test-MdSystemChain($Chain,$Certificate) {
        # Never perform OS trust discovery or revocation requests from tests.
        $policy = $Chain.ChainPolicy
        Confirm-Test ($policy.VerificationFlags -eq 'NoFlag' -and $policy.RevocationMode -eq 'Online' -and
            $policy.ApplicationPolicy[0].Value -ceq $script:SigningOid) 'system trust policy'
        return $false
    }
    $rsa = [Security.Cryptography.RSA]::Create(2048)
    $cert = $null
    try {
        $request = [Security.Cryptography.X509Certificates.CertificateRequest]::new(
            'CN=Offline synthetic test', $rsa, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
        $request.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509KeyUsageExtension]::new(
            [Security.Cryptography.X509Certificates.X509KeyUsageFlags]::DigitalSignature, $true))
        $oids = [Security.Cryptography.OidCollection]::new()
        $null = $oids.Add([Security.Cryptography.Oid]::new($script:SigningOid))
        $request.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($oids,$false))
        $cert = $request.CreateSelfSigned([DateTimeOffset]::UtcNow.AddMinutes(-1), [DateTimeOffset]::UtcNow.AddHours(1))
        $anchor = $cert.GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256)
        $signer = [Security.Cryptography.Pkcs.CmsSigner]::new($cert)
        $signer.IncludeOption = 'EndCertOnly'
        $signer.DigestAlgorithm = [Security.Cryptography.Oid]::new($script:Sha256Oid)
        $info = [Security.Cryptography.Pkcs.ContentInfo]::new($script:body)
        $detached = [Security.Cryptography.Pkcs.SignedCms]::new($info,$true)
        $detached.ComputeSignature($signer,$true)
        $binary = $detached.Encode()
        Assert-MdDetached $binary
        $attached = [Security.Cryptography.Pkcs.SignedCms]::new($info,$false)
        $attached.ComputeSignature($signer,$true)
        Confirm-Refused { Assert-MdSignature $script:body $attached.Encode() $anchor } 'attached CMS' '分离'
        Confirm-Refused { Assert-MdSignature $script:body $binary $script:pin } 'wrong signer pin' '信任锚'
        Confirm-Refused { Assert-MdSignature $script:body $binary $anchor } 'untrusted synthetic chain' '证书链'
        & {
            # Intercept only the final certificate callback to prove the CMS
            # step reached it for the original bytes, never for changed bytes.
            function Assert-MdCertificate($Certificate,$Pin,$ExtraCertificates) {
                if ($Certificate.GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256) -ine $Pin) { throw 'Wrong CMS signer.' }
            }
            Assert-MdSignature $script:body $binary $anchor
            $mutated = $script:body.Clone()
            $mutated[8] = $mutated[8] -bxor 1
            Confirm-Refused { Assert-MdSignature $mutated $binary $anchor } 'changed manifest'
            Confirm-Refused { Assert-MdSignature $script:body ([byte[]]($binary + 0)) $anchor } 'trailing CMS bytes'
        }
    } finally {
        if ($cert) { $cert.Dispose() }
        $rsa.Dispose()
    }
}
Test-MdCryptography

# Offline discovery tests

function Test-MdDiscovery {
    $seen = [Collections.Generic.List[string]]::new()
    function Receive-MdBytes($Tag,$Name,$Limit,$Destination) {
        if ($Destination) { throw 'Check must never obtain a binary.' }
        $seen.Add("$Tag/$Name")
        if (-not $Name) { return ,$script:response }
        if ($Name -ceq $script:Index) { return ,$script:body }
        if ($Name -ceq $script:Proof) { return ,([byte[]]::new(17)) }
        throw 'Unexpected asset'
    }
    function Assert-MdSignature($Bytes,$Signature,$Pin) {
        if ($Pin -cne $script:pin -or $Signature.Length -ne 17 -or $Bytes.Length -ne $script:body.Length) { throw 'Missing proof.' }
        $seen.Add('verified')
    }
    $CertificateSha256 = $script:pin
    $result = Invoke-MdMain
    Confirm-Test ($result.VerifiedTag -ceq 'v2.0.0') 'default check'
    Confirm-Test (($seen -join '|') -ceq '/|v2.0.0/mousedraw-update.json|v2.0.0/mousedraw-update.p7s|verified') 'metadata only'
    $Action = 'RollbackWindows'
    Confirm-Refused { Invoke-MdMain } 'rollback requires tag' '正式标签'
    $Version = 'v2.0.0'
    foreach ($Action in @('UpdateWindows','UpdateAndroid','RollbackWindows')) {
        $SavedAndClosed = $true
        $BackedUpAndExported = $false
        Confirm-Refused { Invoke-MdMain } 'backup required' '备份'
        $SavedAndClosed = $false
        $BackedUpAndExported = $true
        Confirm-Refused { Invoke-MdMain } 'save and exit required' '备份'
    }
    $Action = 'UpdateAndroid'
    $SavedAndClosed = $true
    $Serial = @()
    Confirm-Refused { Invoke-MdMain } 'no automatic selection' 'Serial'
    Confirm-Test ($seen.Count -eq 4) 'preconditions before any requests'
}
Test-MdDiscovery

function Test-MdTransfer([string] $Folder) {
    $path = [IO.Path]::Combine($Folder,'download.exe')
    $size = $script:loaded.Length
    $active = [Threading.CancellationToken]::None
    $aborted = [Threading.CancellationToken]::new($true)
    foreach ($scenario in @('short','large','cancelled','declared','existing','memory','file')) {
        $http = [Net.Http.ByteArrayContent]::new($script:loaded)
        try {
            switch ($scenario) {
                'short' {
                    $http.Headers.ContentLength = $size + 1
                    Confirm-Refused { Copy-MdResponse $http ($size + 1) $true $path $active } 'truncated HTTP body' '不完整'
                }
                'large' {
                    $http.Headers.ContentLength = $size - 1
                    Confirm-Refused { Copy-MdResponse $http ($size - 1) $true $path $active } 'large HTTP body' '超出'
                }
                'cancelled' {
                    Confirm-Refused { Copy-MdResponse $http $size $true $path $aborted } 'cancelled transfer'
                }
                'declared' {
                    Confirm-Refused { Copy-MdResponse $http ($size - 1) $true $path $active } 'oversized header' '声明'
                }
                'existing' {
                    [IO.File]::WriteAllBytes($path,$script:installed)
                    Confirm-Refused { Copy-MdResponse $http $size $true $path $active } 'download destination already exists'
                    Confirm-Test ((Get-MdHash $path) -ceq (Get-TestHash $script:installed)) 'download conflict preserved'
                    [IO.File]::Delete($path)
                }
                'memory' {
                    $result = Copy-MdResponse $http 1MB $false '' $active
                    Confirm-Test ($result -is [byte[]] -and (Get-TestHash $result) -ceq $script:payloadHash) 'metadata response'
                }
                'file' {
                    Copy-MdResponse $http $size $true $path $active
                    Confirm-Test ((Get-MdHash $path) -ceq $script:payloadHash) 'complete HTTP payload'
                    [IO.File]::Delete($path)
                }
            }
            Confirm-Test (-not [IO.File]::Exists($path)) "cleanup $scenario"
        } finally { $http.Dispose() }
    }
}

function Test-MdWindowsPe {
    $record = @{
        ProductName = 'MouseDraw Rust'; FileDescription = 'MouseDraw Rust'
        FileVersion = '1.2.3.0'; ProductVersion = '1.2.3'; OriginalFilename = 'MouseDraw-Rust.exe'
        IsDebug = $false; IsPreRelease = $false; IsPrivateBuild = $false; IsPatched = $false; IsSpecialBuild = $false
        FileMajorPart = 1; FileMinorPart = 2; FileBuildPart = 3; FilePrivatePart = 0
        ProductMajorPart = 1; ProductMinorPart = 2; ProductBuildPart = 3; ProductPrivatePart = 0
    }
    Assert-MdVersionRecord $record '1.2.3' $false
    foreach ($change in @(
        @{ProductName = 'Other Application'}, @{OriginalFilename = 'other.exe'}, @{FileDescription = 'Old'},
        @{IsDebug = $true}, @{IsPreRelease = $true}, @{IsSpecialBuild = $true}, @{IsPatched = $true},
        @{IsPrivateBuild = $true}, @{FileVersion = '1.2.3.1'}, @{ProductVersion = '1.2.3-preview'},
        @{FileMinorPart = 3}, @{ProductBuildPart = 2}, @{ProductPrivatePart = 1}
    )) {
        $bad = $record.Clone()
        foreach ($key in $change.Keys) { $bad[$key] = $change[$key] }
        Confirm-Refused { Assert-MdVersionRecord $bad '1.2.3' $false } 'invalid resource'
    }
    $copy = $record.Clone()
    $copy.ProductVersion = '1.2.3-alpha.1'
    Confirm-Refused { Assert-MdVersionRecord $copy '1.2.3-alpha.1' $false } 'preview suffix in official build'
    $copy.ProductName = 'MouseDraw Rust Preview'
    $copy.FileDescription = $copy.ProductName
    $copy.IsPreRelease = $true
    Assert-MdVersionRecord $copy '1.2.3-alpha.1' $true
    Confirm-Refused { Assert-MdVersionRecord $copy '1.2.3-alpha.1' $false } 'preview identity in updater'
    $synthetic = [byte[]]::new(512)
    $synthetic[0] = 0x4d
    $synthetic[1] = 0x5a
    $synthetic[60] = 128
    $synthetic[128] = 0x50
    $synthetic[129] = 0x45
    $synthetic[132] = 0x64
    $synthetic[133] = 0x86
    $synthetic[134] = 1
    $synthetic[148] = 240
    $synthetic[150] = 2
    $synthetic[152] = 11
    $synthetic[153] = 2
    $stream = [IO.MemoryStream]::new($synthetic)
    try { Assert-MdX64 $stream } finally { $stream.Dispose() }
    foreach ($at in @(0,60,128,132,134,148,150,151,153)) {
        $bad = $synthetic.Clone()
        $bad[$at] = if ($at -eq 151) { 32 } else { 0 }
        $stream = [IO.MemoryStream]::new($bad)
        try { Confirm-Refused { Assert-MdX64 $stream } "invalid PE offset $at" }
        finally { $stream.Dispose() }
    }
    foreach ($signature in @(
        @{Status = 'Valid'; SignatureType = 'Catalog'},
        @{Status = 'NotSigned'; SignatureType = 'None'},
        @{Status = 'HashMismatch'; SignatureType = 'Authenticode'}
    )) {
        Confirm-Refused { Assert-MdAuthenticode $signature $script:pin } 'non-embedded or invalid signature' 'Authenticode'
    }
}
Test-MdWindowsPe

function Test-MdWindows([string] $Folder) {
    # Exercise actual same-directory File.Replace on plain synthetic bytes.
    # An installed program, Authenticode lookup and process list are never used.
    $target = [IO.Path]::Combine($Folder,$script:Exe)
    [IO.File]::WriteAllBytes($target,$script:installed)
    $old = Get-TestHash $script:installed
    $script:fetches = 0
    $script:failure = ''
    function Get-MdWindowsIdentity($File,$Pin) {
        $hash = Get-MdHash $File
        if ($hash -ceq $old) {
            if ($script:failure -eq 'foreign') { throw '旧版文件' }
            return [version]'1.0.0.0'
        }
        if ($hash -cne $script:payloadHash) { throw 'unknown PE' }
        if ($File -cne $target) {
            Confirm-TestReadLocked $target
            Confirm-TestReadLocked $File
        }
        if ($script:failure -eq 'unsigned') { throw '缺少签名' }
        if ($script:failure -eq 'after' -and $File -ceq $target) { throw '模拟发布后校验失败' }
        return [version]'2.0.0.0'
    }
    function Receive-MdBytes($Tag,$Name,$Limit,$Destination) {
        $script:fetches++
        $data = if ($script:failure -eq 'hash') { [byte[]]@(5) }
            elseif ($Tag -ceq 'v1.0.0') { $script:installed }
            else { $script:loaded }
        [IO.File]::WriteAllBytes($Destination,$data)
        if ($script:failure -eq 'race') { [IO.File]::AppendAllText($target,'external') }
    }
    $settings = [IO.Path]::Combine($Folder,'unrelated')
    [IO.File]::WriteAllText($settings,'unchanged')
    Confirm-Refused { Update-MdWindows $script:record $script:pin $settings $false } 'unrelated path' '正式版'
    Confirm-Refused { Update-MdWindows $script:record $script:pin $target $true } 'rollback to newer version' '回退须明确选择更早的正式标签'
    $script:running = $true
    Confirm-Refused { Update-MdWindows $script:record $script:pin $target $false } 'running app' '运行'
    $script:running = $false
    [IO.File]::SetAttributes($target,[IO.FileAttributes]::ReadOnly)
    try { Confirm-Refused { Update-MdWindows $script:record $script:pin $target $false } 'read-only' '只读' }
    finally { [IO.File]::SetAttributes($target,[IO.FileAttributes]::Normal) }
    $script:failure = 'foreign'
    Confirm-Refused { Update-MdWindows $script:record $script:pin $target $false } 'foreign application' '旧版'
    Confirm-Test ($script:fetches -eq 0) 'no binaries before target verification'
    $script:failure = ''
    $busy = [IO.File]::OpenRead($target)
    try { Confirm-Refused { Update-MdWindows $script:record $script:pin $target $false } 'externally locked destination' }
    finally { $busy.Dispose() }
    Confirm-Test ((Get-MdHash $target) -ceq $old) 'locked file untouched'
    foreach ($reason in @('hash','unsigned','after')) {
        $script:failure = $reason
        $pattern = @{hash = 'SHA-256'; unsigned = '签名'; after = '已恢复'}
        Confirm-Refused { Update-MdWindows $script:record $script:pin $target $false } $reason $pattern[$reason]
        Confirm-Test ((Get-MdHash $target) -ceq $old) 'original retained'
    }
    $script:failure = 'race'
    Confirm-Refused { Update-MdWindows $script:record $script:pin $target $false } 'conflict' '变化'
    Confirm-Test ([IO.File]::ReadAllText($target).EndsWith('external')) 'no clobber'
    [IO.File]::WriteAllBytes($target,$script:installed)
    $script:failure = ''
    $null = Update-MdWindows $script:record $script:pin $target $false
    Confirm-Test ((Get-MdHash $target) -ceq $script:payloadHash) 'successful replacement'
    $count = $script:fetches
    $null = Update-MdWindows $script:record $script:pin $target $false
    Confirm-Test ($script:fetches -eq $count) 'already installed'
    $older = @{ Version = '1.0.0'; Tag = 'v1.0.0'; Files = @{} }
    $older.Files[$script:Exe] = @{ Name = $script:Exe; Size = $script:installed.Length; Hash = $old }
    Confirm-Refused { Update-MdWindows $older $script:pin $target $false } 'implicit downgrade'
    $null = Update-MdWindows $older $script:pin $target $true
    Confirm-Test ((Get-MdHash $target) -ceq $old) 'explicit rollback'
    $link = [IO.Path]::Combine($Folder,'link')
    $real = [IO.Path]::Combine($Folder,'separate')
    $null = [IO.Directory]::CreateDirectory($real)
    try {
        $null = New-Item -ItemType Junction -Path $link -Target $real
        Confirm-Refused { Assert-MdPath ([IO.Path]::Combine($link,$script:Exe)) } 'ancestor junction' '重解析'
    } finally {
        if ([IO.Directory]::Exists($link)) { [IO.Directory]::Delete($link,$false) }
        [IO.Directory]::Delete($real,$false)
    }
    Confirm-Test ([IO.File]::ReadAllText($settings) -ceq 'unchanged') 'unrelated data unchanged'
    Confirm-Test ([IO.Directory]::GetFiles($Folder).Length -eq 2) 'no partial backup or download'
    [IO.File]::Delete($settings)
    [IO.File]::Delete($target)
}

# Offline Android devices

function Test-MdAndroid([string] $Folder) {
    $package = [IO.Path]::Combine($Folder,$script:Apk)
    [IO.File]::WriteAllBytes($package,$script:loaded)
    $sdk = @{ Adb = 'adb'; Java = 'java'; Signer = 'signer'; Aapt = 'aapt' }
    $script:fault = ''
    $script:updated = @{}
    $script:installs = [Collections.Generic.List[string]]::new()
    $script:unreachable = $false
    $ids = @('USB100','127.0.0.1:4444')
    function Invoke-MdTool($Program,[string[]]$Arguments,$Purpose,$Destination='') {
        $cmd = $Arguments -join ' '
        if ($Program -eq 'java' -or $Program -eq 'aapt') {
            $file = $Arguments[-1]
            $isNew = (Get-MdHash $file) -ceq $script:payloadHash
            if ($Program -eq 'java') {
                if ($cmd -notmatch '^-Xmx512m .* -jar signer verify --verbose --print-certs ') { throw 'unexpected verification' }
                Confirm-TestReadLocked $file
                $key = if ($script:fault -eq 'otherKey' -and -not $isNew) { 'c' * 64 } else { $script:androidPin }
                return "Verified using v2 scheme (APK Signature Scheme v2): true`nSigner #1 certificate SHA-256 digest: $key"
            }
            if ($cmd -notmatch '^dump badging ') { throw 'unexpected APK metadata query' }
            $name = if ($script:fault -eq 'preview' -and -not $isNew) { 'studio.mousedraw.preview' } else { 'studio.mousedraw' }
            $code = if ($isNew) { 200 } elseif ($script:fault -eq 'newer') { 300 } else { 100 }
            $value = if ($isNew) { '2.0.0' } else { '1.0.0' }
            return "package: name='$name' versionCode='$code' versionName='$value'`nnative-code: 'arm64-v8a'"
        }
        if ($Program -ne 'adb') { throw 'unexpected executable' }
        if ($cmd -ceq 'devices -l') {
            return "List of devices attached`nUSB100 device usb:1-2`n127.0.0.1:4444 device`nUSB404 offline"
        }
        $device = $Arguments[1]
        if ($Arguments[0] -cne '-s' -or $ids -cnotcontains $device) { throw 'not an authorized device' }
        $sub = $Arguments[2..($Arguments.Length-1)] -join ' '
        switch -CaseSensitive ($sub) {
            'get-state' { return 'device' }
            'shell ps -A -o NAME' {
                if ($script:fault -eq 'open' -and $device -ceq 'USB100') { return "NAME`ninit`nstudio.mousedraw:engine" }
                return "NAME`ninit`nsystem_server"
            }
            'shell getprop ro.product.cpu.abilist64' { return 'arm64-v8a' }
            'shell pm path studio.mousedraw' {
                if ($script:unreachable) { throw 'connection lost' }
                if ($script:fault -eq 'path') { return 'package:/data/app/../other/base.apk' }
                return 'package:/data/app/~~example==/studio.mousedraw-1==/base.apk'
            }
            'exec-out cat /data/app/~~example==/studio.mousedraw-1==/base.apk' {
                if ($script:updated[$device]) { [IO.File]::WriteAllBytes($Destination,$script:loaded) }
                else { [IO.File]::WriteAllBytes($Destination,$script:installed) }
                return
            }
            "install -r $package" {
                if ($Arguments.Count -ne 5) { throw 'unsafe install flags' }
                Confirm-TestReadLocked $package
                $script:installs.Add($device)
                if ($script:fault -eq 'partial' -and $device -ceq 'USB100') { return 'Failure [synthetic]' }
                if ($script:fault -eq 'disconnect') { $script:unreachable = $true; throw 'no reply' }
                $script:updated[$device] = $true
                if ($script:fault -eq 'ambiguous') { throw 'no reply' }
                return 'Success'
            }
            default { throw 'Unexpected ADB command' }
        }
    }
    $available = @(Get-MdDevices $sdk)
    Confirm-Test ($available.Count -eq 3 -and $available[0].Connection -ceq 'USB' -and
        $available[1].Connection -match 'TCP' -and $available[2].State -ceq 'offline') 'USB, wireless and offline'
    Confirm-Refused { Assert-MdSelection @('USB100','USB100') } 'duplicate device'
    Confirm-Refused { Assert-MdSelection @('-d') } 'serial cannot add flags'
    Confirm-Refused { Assert-MdSelection @('one two') } 'invalid serial'
    $report = @(Install-MdBatch $sdk @('USB100','USB404') $script:record $Folder $package $false)
    Confirm-Test ($report[0].Status -ceq 'Skipped' -and $report[1].Status -ceq 'Blocked') 'offline aborts batch'
    foreach ($failure in @('otherKey','newer','path','preview','open')) {
        $script:fault = $failure
        $report = @(Install-MdBatch $sdk $ids $script:record $Folder $package $false)
        Confirm-Test ($report.Count -eq 2 -and $report[0].Status -ceq 'Blocked' -and $script:installs.Count -eq 0) $failure
    }
    $script:fault = 'partial'
    $report = @(Install-MdBatch $sdk $ids $script:record $Folder $package $false)
    Confirm-Test ($report[0].Status -ceq 'Retained' -and $report[1].Status -ceq 'Updated') 'report each device'
    $script:fault = ''
    $report = @(Install-MdBatch $sdk $ids $script:record $Folder $package $false)
    Confirm-Test ($report[0].Status -ceq 'Updated' -and $report[1].Status -ceq 'Current') 'retry failed device only'
    Confirm-Test (($script:installs -join ',') -ceq 'USB100,127.0.0.1:4444,USB100') 'only selected installs'
    $script:updated.Clear()
    $script:fault = 'ambiguous'
    $report = @(Install-MdBatch $sdk @('USB100') $script:record $Folder $package $false)
    Confirm-Test ($report[0].Status -ceq 'VerifiedAfterError') 'commit after lost response'
    $script:updated.Clear()
    $script:fault = 'disconnect'
    $report = @(Install-MdBatch $sdk @('USB100') $script:record $Folder $package $false)
    Confirm-Test ($report[0].Status -ceq 'VerifyDevice') 'device state cannot be verified'
    Confirm-Test ($script:installs.Count -eq 5) 'no forced fallback or repeated install'
    Confirm-Test ([IO.Directory]::GetFiles($Folder).Length -eq 1) 'all installed APK copies removed'
    [IO.File]::Delete($package)
}

$workspace = [IO.Directory]::CreateTempSubdirectory('md-offline-').FullName
try {
    Test-MdTransfer $workspace
    Test-MdWindows $workspace
    Test-MdAndroid $workspace
    Write-Host "Passed $script:checks offline MouseDraw updater checks."
} finally {
    if ([IO.Directory]::GetFileSystemEntries($workspace).Length -eq 0) { [IO.Directory]::Delete($workspace,$false) }
}
