#requires -Version 7.4
# This tool is opt-in. It never registers an updater or starts an application.
[CmdletBinding()]
param(
    [ValidateSet('Check','UpdateWindows','RollbackWindows','ListAndroid','UpdateAndroid')]
    [string] $Action = 'Check',
    [string] $Version,
    [string] $CertificateSha256,
    [switch] $SavedAndClosed,
    [switch] $BackedUpAndExported,
    [string] $WindowsExe,
    [string[]] $Serial,
    [string] $AndroidCertificateSha256,
    [string] $SdkRoot,
    [string] $JavaExe,
    [string] $BuildToolsVersion = '36.0.0'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$script:Repository = 'mousekkkss/MouseDraw-Rust'
$script:AppId = 'studio.mousedraw'
$script:Exe = 'MouseDraw-Rust.exe'
$script:Apk = 'MouseDraw-Rust-Android-arm64.apk'
$script:Index = 'mousedraw-update.json'
$script:Proof = 'mousedraw-update.p7s'
$script:PayloadNames = @($script:Exe, $script:Apk, 'MouseDraw-Rust-Windows-x64-portable.zip', 'MouseDraw-Rust-Windows-x64-setup.exe')
$script:Sha256Oid = '2.16.840.1.101.3.4.2.1'
$script:SigningOid = '1.3.6.1.5.5.7.3.3'

function Get-MdVersion([string] $Text) {
    if ($Text -cnotmatch '\A(?:0|[1-9][0-9]{0,4})(?:\.(?:0|[1-9][0-9]{0,4})){2}\z') {
        throw '需要三段正式版本号 X.Y.Z。'
    }
    $v = [version]::Parse("$Text.0")
    if ([Math]::Max([Math]::Max($v.Major,$v.Minor),$v.Build) -gt 65535) { throw '版本号超出 PE 限制。' }
    return $v
}

function Assert-MdPin([string] $Pin) {
    if ($Pin -cnotmatch '\A[0-9a-fA-F]{64}\z') { throw '请从独立可信渠道核对并指定证书 SHA-256 指纹，使用 64 位十六进制。' }
}

function Get-MdJson([byte[]] $Bytes) {
    if ($Bytes.Length -ge 3 -and $Bytes[0] -eq 239 -and $Bytes[1] -eq 187 -and $Bytes[2] -eq 191) {
        throw 'JSON 不能带 BOM。'
    }
    $text = [Text.UTF8Encoding]::new($false,$true).GetString($Bytes)
    return [Text.Json.JsonDocument]::Parse($text)
}

function Get-MdFields([Text.Json.JsonElement] $Item, [string[]] $Keys, [switch] $Exact) {
    if ($Item.ValueKind -ne 'Object') { throw '发布元数据应为对象。' }
    $map = @{}
    foreach ($field in $Item.EnumerateObject()) {
        if ($map.ContainsKey($field.Name)) { throw '发布元数据含重复字段。' }
        if ($Exact -and $Keys -cnotcontains $field.Name) { throw '签名清单含未知字段。' }
        $map[$field.Name] = $field.Value
    }
    foreach ($key in $Keys) {
        if ($map.Keys -cnotcontains $key) { throw "缺少必填字段 $key。" }
    }
    return $map
}

function Get-MdSize([Text.Json.JsonElement] $Item, [long] $Maximum) {
    $n = $Item.GetInt64()
    if ($n -le 0 -or $n -gt $Maximum) { throw '文件长度或版本代码越界。' }
    return $n
}

function Read-MdRelease([byte[]] $Bytes, [string] $Tag) {
    $json = Get-MdJson $Bytes
    try {
        $row = Get-MdFields $json.RootElement @('tag_name','draft','prerelease','assets')
        $tagName = $row['tag_name'].GetString()
        if ($row.draft.GetBoolean() -or $row.prerelease.GetBoolean() -or
            $tagName -cnotmatch '\Av[0-9.]+' -or ($Tag -and $Tag -cne $tagName)) {
            throw '拒绝草稿、预览或标签不一致的发布。'
        }
        $null = Get-MdVersion $tagName.Substring(1)
        $files = @{}
        $need = $script:PayloadNames + @($script:Index, $script:Proof)
        foreach ($entry in $row.assets.EnumerateArray()) {
            $asset = Get-MdFields $entry @('name','state','size','browser_download_url')
            $name = $asset.name.GetString()
            if ($need -notcontains $name) { continue }
            if ($need -cnotcontains $name -or $files.ContainsKey($name) -or
                $asset.state.GetString() -cne 'uploaded' -or
                $asset.browser_download_url.GetString() -cne "https://github.com/$script:Repository/releases/download/$tagName/$name") {
                throw '发布文件尚未就绪、重名或地址不符。'
            }
            $cap = if ($name -ceq $script:Index) { 64KB } elseif ($name -ceq $script:Proof) { 256KB } else { 2GB - 1 }
            $files[$name] = Get-MdSize $asset.size $cap
        }
        if ($files.Count -ne $need.Count) { throw '正式发布缺少更新清单、签名或安装包。' }
        return @{ Tag = $tagName; Files = $files }
    } finally { $json.Dispose() }
}

function Read-MdManifest([byte[]] $Bytes, [hashtable] $Release) {
    $json = Get-MdJson $Bytes
    try {
        $root = Get-MdFields $json.RootElement @('schema','version','androidCode','commit','androidPackage','androidCert','files') -Exact
        $number = $root.version.GetString()
        $null = Get-MdVersion $number
        if ($root.schema.GetInt32() -ne 1 -or "v$number" -cne $Release.Tag -or
            $root.androidPackage.GetString() -cne $script:AppId -or
            $root.androidCert.GetString() -cnotmatch '\A[0-9a-f]{64}\z' -or
            $root.commit.GetString() -cnotmatch '\A[0-9a-f]{40}\z') { throw '更新清单身份、版本或摘要格式不符。' }
        $code = Get-MdSize $root.androidCode 2100000000
        $files = @{}
        foreach ($entry in $root.files.EnumerateArray()) {
            $item = Get-MdFields $entry @('name','size','sha256') -Exact
            $name = $item.name.GetString()
            $size = Get-MdSize $item.size (2GB - 1)
            $hash = $item.sha256.GetString()
            if ($script:PayloadNames -cnotcontains $name -or $files.ContainsKey($name) -or
                $hash -cnotmatch '\A[0-9a-f]{64}\z' -or $Release.Files[$name] -ne $size) {
                throw '签名清单中有重名、非法摘要、意外文件或长度不符。'
            }
            $files[$name] = @{ Name = $name; Size = $size; Hash = $hash }
        }
        if ($files.Count -ne $script:PayloadNames.Count) { throw '签名清单未列全安装包。' }
        return @{
            Version = $number; Tag = $Release.Tag; Code = $code; Commit = $root.commit.GetString()
            AndroidCert = $root.androidCert.GetString(); Files = $files
        }
    } finally { $json.Dispose() }
}

# Certificates and detached CMS

function Test-MdSystemChain($Chain, $Certificate) {
    return $Chain.Build($Certificate)
}

function Assert-MdCertificate($Certificate, [string] $Pin, $ExtraCertificates) {
    Assert-MdPin $Pin
    if ($null -eq $Certificate -or $Certificate.GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256) -ine $Pin) {
        throw '签名证书与独立信任锚不符。'
    }
    $usage = $Certificate.Extensions['2.5.29.15']
    $enhanced = $Certificate.Extensions['2.5.29.37']
    $constraints = $Certificate.Extensions['2.5.29.19']
    if (-not $usage -or -not $usage.KeyUsages.HasFlag([Security.Cryptography.X509Certificates.X509KeyUsageFlags]::DigitalSignature) -or
        -not $enhanced -or -not $enhanced.EnhancedKeyUsages[$script:SigningOid] -or
        ($constraints -and $constraints.CertificateAuthority)) { throw '证书必须明确允许代码签名及数字签名，并且不能为 CA。' }
    $chain = [Security.Cryptography.X509Certificates.X509Chain]::new()
    try {
        $policy = $chain.ChainPolicy
        $policy.RevocationMode = 'Online'
        $policy.RevocationFlag = 'ExcludeRoot'
        $policy.VerificationFlags = 'NoFlag'
        $policy.UrlRetrievalTimeout = [timespan]::FromSeconds(15)
        $null = $policy.ApplicationPolicy.Add([Security.Cryptography.Oid]::new($script:SigningOid))
        if ($ExtraCertificates) { $policy.ExtraStore.AddRange($ExtraCertificates) }
        if (-not (Test-MdSystemChain $chain $Certificate)) { throw '签名证书链无效、已过期或吊销状态无法确认。' }
    } finally { $chain.Dispose() }
}

function Assert-MdDetached([byte[]] $Bytes) {
    # A SignedCms configured by the caller for detached verification must
    # also reject an encoded SignedData that carries its own eContent.
    $asn = [System.Formats.Asn1.AsnReader]::new([ReadOnlyMemory[byte]]::new($Bytes), [System.Formats.Asn1.AsnEncodingRules]::BER)
    $wrapper = $asn.ReadSequence()
    $asn.ThrowIfNotEmpty()
    if ($wrapper.ReadObjectIdentifier() -cne '1.2.840.113549.1.7.2') { throw '需要 CMS SignedData。' }
    $tag = [System.Formats.Asn1.Asn1Tag]::new([System.Formats.Asn1.TagClass]::ContextSpecific, 0, $true)
    $body = $wrapper.ReadSequence($tag)
    $wrapper.ThrowIfNotEmpty()
    $signed = $body.ReadSequence()
    $body.ThrowIfNotEmpty()
    $null = $signed.ReadInteger()
    $null = $signed.ReadEncodedValue()
    $content = $signed.ReadSequence()
    if ($content.ReadObjectIdentifier() -cne '1.2.840.113549.1.7.1' -or $content.HasData) {
        throw '更新清单只允许二进制分离签名。'
    }
}

function Assert-MdSignature([byte[]] $Bytes, [byte[]] $Signature, [string] $Pin) {
    Assert-MdPin $Pin
    Assert-MdDetached $Signature
    $info = [Security.Cryptography.Pkcs.ContentInfo]::new($Bytes)
    $cms = [Security.Cryptography.Pkcs.SignedCms]::new($info, $true)
    $cms.Decode($Signature)
    if ($cms.SignerInfos.Count -ne 1 -or $cms.SignerInfos[0].DigestAlgorithm.Value -cne $script:Sha256Oid) {
        throw '更新清单需要唯一的 SHA-256 签名。'
    }
    # Verify the exact downloaded bytes. Trust, EKU and revocation are
    # independently required below, including for the pinned leaf.
    $cms.CheckSignature($true)
    Assert-MdCertificate $cms.SignerInfos[0].Certificate $Pin $cms.Certificates
}

function Assert-MdRedirect([uri] $Address) {
    if (-not $Address -or -not $Address.IsAbsoluteUri -or $Address.Scheme -cne 'https' -or
        -not $Address.IsDefaultPort -or $Address.UserInfo -or $Address.Fragment -or
        $Address.IdnHost -cnotin @('release-assets.githubusercontent.com','objects.githubusercontent.com') -or
        $Address.AbsolutePath -cnotmatch '\A/github-production-release-asset(?:-2e65be)?/[0-9]+/[A-Za-z0-9._-]+\z') {
        throw '拒绝不属于 GitHub 正式发布资源的跳转。'
    }
}

function Copy-MdResponse(
    [Net.Http.HttpContent] $Content, [long] $Limit, [bool] $ExactLength,
    [string] $Destination, [Threading.CancellationToken] $Cancellation
) {
    $declared = $Content.Headers.ContentLength
    if ($null -ne $declared -and ($declared -gt $Limit -or ($ExactLength -and $declared -ne $Limit))) {
        throw '服务端声明的长度不符。'
    }
    $stream = $Content.ReadAsStream($Cancellation)
    $sink = $null
    $complete = $false
    try {
        if ($Destination) {
            Assert-MdPath ([IO.Path]::GetDirectoryName($Destination)) -Directory
            $sink = [IO.FileStream]::new($Destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        } else { $sink = [IO.MemoryStream]::new() }
        $buffer = [byte[]]::new(131072)
        while (($n = $stream.ReadAsync($buffer, 0, $buffer.Length, $Cancellation).GetAwaiter().GetResult()) -gt 0) {
            if ($sink.Length + $n -gt $Limit) { throw '下载长度超出许可范围。' }
            $sink.Write($buffer,0,$n)
        }
        $Cancellation.ThrowIfCancellationRequested()
        if ($sink.Length -eq 0 -or ($ExactLength -and $sink.Length -ne $Limit) -or
            ($null -ne $declared -and $sink.Length -ne $declared)) { throw '下载内容不完整。' }
        if ($Destination) { $sink.Flush($true); $complete = $true; return }
        return ,$sink.ToArray()
    } finally {
        $stream.Dispose()
        if ($null -ne $sink) {
            $sink.Dispose()
            if ($Destination -and -not $complete) { Remove-MdTemporary $Destination }
        }
    }
}

function Receive-MdBytes([string] $Tag, [string] $Name, [long] $Limit, [string] $Destination) {
    if ($Tag) {
        if ($Tag -cnotmatch '\Av') { throw '需要正式 vX.Y.Z 标签。' }
        $null = Get-MdVersion $Tag.Substring(1)
    }
    if ($Name) {
        if (-not $Tag -or ($script:PayloadNames + @($script:Index,$script:Proof)) -cnotcontains $Name) {
            throw '拒绝未知下载文件。'
        }
        $address = [uri]"https://github.com/$script:Repository/releases/download/$Tag/$Name"
    } else {
        $suffix = if ($Tag) { "tags/$Tag" } else { 'latest' }
        $address = [uri]"https://api.github.com/repos/$script:Repository/releases/$suffix"
    }
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.UseCookies = $false
    $handler.UseDefaultCredentials = $false
    $handler.CheckCertificateRevocationList = $true
    $client = [Net.Http.HttpClient]::new($handler)
    $client.DefaultRequestHeaders.UserAgent.ParseAdd('MouseDraw-Rust-Update/1')
    $client.Timeout = [timespan]::FromSeconds(45)
    $timer = [Threading.CancellationTokenSource]::new([timespan]::FromMinutes(10))
    try {
        for ($hop = 0; $hop -le 1; $hop++) {
            $reply = $client.GetAsync($address, [Net.Http.HttpCompletionOption]::ResponseHeadersRead, $timer.Token).GetAwaiter().GetResult()
            try {
                if ($hop -eq 0 -and $Name -and [int]$reply.StatusCode -in @(301,302,303,307,308)) {
                    $address = $reply.Headers.Location
                    Assert-MdRedirect $address
                    continue
                }
                if ([int]$reply.StatusCode -ne 200) { throw "正式发布请求失败，HTTP $([int]$reply.StatusCode)。" }
                return Copy-MdResponse $reply.Content $Limit ([bool]$Name) $Destination $timer.Token
            } finally { $reply.Dispose() }
        }
        throw '发布资源跳转次数过多。'
    } finally { $timer.Dispose(); $client.Dispose() }
}

function Get-MdRelease([string] $Tag, [string] $Pin) {
    Assert-MdPin $Pin
    $metadata = Receive-MdBytes $Tag '' 2MB ''
    $release = Read-MdRelease $metadata $Tag
    $body = Receive-MdBytes $release.Tag $script:Index $release.Files[$script:Index] ''
    $signature = Receive-MdBytes $release.Tag $script:Proof $release.Files[$script:Proof] ''
    Assert-MdSignature $body $signature $Pin
    return Read-MdManifest $body $release
}

# Local files and Windows installation

function Assert-MdPath([string] $File, [switch] $Directory, [switch] $Writable) {
    # Drive-qualified local paths only. Validate each directory before
    # inspecting its child so a junction cannot redirect a replacement.
    if ($File -cnotmatch '\A[A-Za-z]:\\[^/:"<>|?*\x00-\x1F]+\z' -or $File -cne [IO.Path]::GetFullPath($File)) {
        throw '仅支持规范的本机绝对路径。'
    }
    $root = [IO.Path]::GetPathRoot($File)
    if ([IO.DriveInfo]::new($root).DriveType -ne 'Fixed') { throw '只允许本机固定磁盘。' }
    $item = $root
    foreach ($segment in $File.Substring($root.Length).Split('\')) {
        if (-not $segment -or $segment -match '[. ]$') { throw '文件路径含非标准分段。' }
        $item = [IO.Path]::Combine($item,$segment)
        $flags = [IO.File]::GetAttributes($item)
        if ($flags.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw '路径包含重解析点，拒绝继续。' }
    }
    if ($flags.HasFlag([IO.FileAttributes]::Directory) -ne [bool]$Directory) { throw '文件路径类型不符。' }
    if ($Writable -and $flags.HasFlag([IO.FileAttributes]::ReadOnly)) { throw '目标文件为只读。' }
}

function Get-MdHash([string] $File) {
    Assert-MdPath $File
    $stream = [IO.File]::OpenRead($File)
    try { return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant() }
    finally { $stream.Dispose() }
}

function Assert-MdPayload([string] $File, [hashtable] $Entry) {
    Assert-MdPath $File
    if ([IO.FileInfo]::new($File).Length -ne $Entry.Size -or (Get-MdHash $File) -cne $Entry.Hash) {
        throw '安装包与签名清单的 SHA-256 或长度不符。'
    }
}

function Remove-MdTemporary([string] $File) {
    if ([IO.File]::Exists($File)) {
        Assert-MdPath $File -Writable
        [IO.File]::Delete($File)
    }
}

function Assert-MdClosed {
    if ([Diagnostics.Process]::GetProcessesByName('MouseDraw-Rust').Length -gt 0) {
        throw 'MouseDraw-Rust 正在运行。请先保存并正常退出。'
    }
}

function Assert-MdAuthenticode($Sig, [string] $Pin) {
    if ($sig.Status -ne 'Valid' -or $sig.SignatureType -ne 'Authenticode') {
        throw '正式 EXE 必须有有效的嵌入式 Authenticode 签名。'
    }
    Assert-MdCertificate $sig.SignerCertificate $Pin $null
}

function Assert-MdVersionRecord($Meta, [string] $Version, [bool] $Preview) {
    $name = if ($Preview) { 'MouseDraw Rust Preview' } else { 'MouseDraw Rust' }
    if ($Meta.ProductName -cne $name -or $Meta.FileDescription -cne $name -or
        $Meta.OriginalFilename -cne $script:Exe -or $Meta.IsPreRelease -ne $Preview -or
        $Meta.IsDebug -or $Meta.IsPrivateBuild -or $Meta.IsPatched -or $Meta.IsSpecialBuild) {
        throw 'PE 产品名、文件名或正式版和预览版标志不符。'
    }
    if ($Meta.ProductVersion -cne $Version -or
        $Version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?(?:\+[A-Za-z0-9.-]+)?\z') {
        throw 'PE 产品版本不符。'
    }
    $base = if ($Preview) { ($Version -split '[-+]',2)[0] } else { $Version }
    $v = Get-MdVersion $base
    if ($Meta.FileVersion -cne $v.ToString(4) -or
        $Meta.FileMajorPart -ne $v.Major -or $Meta.FileMinorPart -ne $v.Minor -or
        $Meta.FileBuildPart -ne $v.Build -or $Meta.FilePrivatePart -ne 0 -or
        $Meta.ProductMajorPart -ne $v.Major -or $Meta.ProductMinorPart -ne $v.Minor -or
        $Meta.ProductBuildPart -ne $v.Build -or $Meta.ProductPrivatePart -ne 0) { throw 'PE 版本资源不一致。' }
}

function Assert-MdX64([IO.Stream] $Stream) {
    $pe = [IO.BinaryReader]::new($Stream,[Text.Encoding]::ASCII,$true)
    try {
        if ($pe.ReadUInt16() -ne 0x5A4D) { throw 'EXE 头无效。' }
        $pe.BaseStream.Position = 0x3c
        $offset = $pe.ReadUInt32()
        if ($offset -lt 64 -or [long]$offset + 136 -gt $Stream.Length) { throw 'PE 头位置无效。' }
        $pe.BaseStream.Position = $offset
        if ($pe.ReadUInt32() -ne 0x4550 -or $pe.ReadUInt16() -ne 0x8664 -or $pe.ReadUInt16() -eq 0) {
            throw '需要 Windows x64 程序。'
        }
        $pe.BaseStream.Position = $offset + 20
        $bytes = $pe.ReadUInt16()
        $flags = $pe.ReadUInt16()
        if ($bytes -lt 112 -or $offset + 24 + $bytes -gt $Stream.Length -or
            ($flags -band 0x2002) -ne 2 -or $pe.ReadUInt16() -ne 0x20b) { throw '需要 PE32+ 可执行程序。' }
    } finally { $pe.Dispose() }
}

# Packaging can call this before the first signature exists. Installation
# always calls Get-MdWindowsIdentity, which additionally verifies the signer.
function Assert-MdWindowsPe {
    [CmdletBinding()]
    param([Parameter(Mandatory)][string] $File, [Parameter(Mandatory)][string] $Version, [switch] $Preview)
    $absolute = [IO.Path]::GetFullPath($File,$PWD.ProviderPath)
    Assert-MdPath $absolute
    $read = [IO.File]::OpenRead($absolute)
    try {
        Assert-MdX64 $read
        $meta = [Diagnostics.FileVersionInfo]::GetVersionInfo($absolute)
        Assert-MdVersionRecord $meta $Version ([bool]$Preview)
    } finally { $read.Dispose() }
}

function Get-MdWindowsIdentity([string] $File, [string] $Pin) {
    Assert-MdPath $File
    $read = [IO.File]::OpenRead($File)
    try {
        $sig = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $File
        Assert-MdAuthenticode $sig $Pin
        $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($File).ProductVersion
        Assert-MdWindowsPe -File $File -Version $version
        return Get-MdVersion $version
    } finally { $read.Dispose() }
}

function Get-MdWindowsState([string] $File) {
    Assert-MdPath $File -Writable
    $info = [IO.FileInfo]::new($File)
    return "$($info.CreationTimeUtc.Ticks)/$($info.LastWriteTimeUtc.Ticks)/$($info.Length)/$(Get-MdHash $File)"
}

function Publish-MdWindows(
    [string] $Target, [string] $Staged, [string] $Before, [hashtable] $Entry, [version] $Desired, [string] $Pin
) {
    $backup = "$Target.$([guid]::NewGuid().ToString('N')).previous"
    if ([IO.Path]::GetDirectoryName($Target) -cne [IO.Path]::GetDirectoryName($Staged)) {
        throw '替换文件必须位于原安装目录。'
    }
    $oldHash = $Before.Split('/')[-1]
    Assert-MdPath $Target -Writable
    Assert-MdPath $Staged
    # ReplaceFile needs read and delete access on the old file. Deny
    # concurrent writers but allow that rename, and release *both* handles
    # before postflight so that restoring the backup remains possible.
    $sharing = [IO.FileShare]::Read -bor [IO.FileShare]::Delete
    $targetRead = [IO.File]::Open($Target,[IO.FileMode]::Open,[IO.FileAccess]::Read,$sharing)
    try {
        try {
            $stageRead = [IO.File]::OpenRead($Staged)
            try {
                Assert-MdPayload $Staged $Entry
                if ((Get-MdWindowsIdentity $Staged $Pin) -ne $Desired) { throw '下载程序版本和已签清单不一致。' }
                if ((Get-MdWindowsState $Target) -cne $Before) { throw '更新期间原文件已变化。' }
                Assert-MdClosed
                Assert-MdPath $Target -Writable
                Assert-MdPath $Staged
            } finally { $stageRead.Dispose() }
            [IO.File]::Replace($Staged,$Target,$backup,$false)
        } finally { $targetRead.Dispose() }
        if ((Get-MdHash $backup) -cne $oldHash) { throw '原程序在替换瞬间有冲突。' }
        Assert-MdPayload $Target $Entry
        if ((Get-MdWindowsIdentity $Target $Pin) -ne $Desired) { throw '替换后的程序版本异常。' }
    } catch {
        $reason = $_.Exception.Message
        if (-not [IO.File]::Exists($backup)) { throw }
        try {
            if ((Get-MdHash $backup) -cne $oldHash) { throw '旧副本不符。' }
            Assert-MdClosed
            if ([IO.File]::Exists($Target)) {
                Assert-MdPath $Target -Writable
                Assert-MdPayload $Target $Entry
                $rejected = "$backup.rejected"
                [IO.File]::Replace($backup,$Target,$rejected,$false)
                try { Remove-MdTemporary $rejected } catch { Write-Warning "已回退，保留临时副本 $rejected。" }
            } else {
                Assert-MdPath ([IO.Path]::GetDirectoryName($Target)) -Directory
                [IO.File]::Move($backup,$Target,$false)
            }
            if ((Get-MdHash $Target) -cne $oldHash) { throw '回退复核失败。' }
        } catch {
            throw "更新失败，遇到冲突或无法确认回退。请勿启动应用，检查原文件和备份 $backup。$reason"
        }
        throw "更新失败，已恢复原 EXE。$reason"
    }
    try { Remove-MdTemporary $backup }
    catch { Write-Warning "已更新，临时备份仍在 $backup。" }
}

function Update-MdWindows([hashtable] $Release, [string] $Pin, [string] $File, [bool] $Rollback) {
    if (-not $File) {
        $root = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
        $File = [IO.Path]::Combine($root, 'Programs', 'MouseDraw-Rust', $script:Exe)
    }
    if ([IO.Path]::GetFileName($File) -cne $script:Exe) { throw '需要指定已安装正式版 MouseDraw-Rust.exe。' }
    Assert-MdClosed
    $before = Get-MdWindowsState $File
    $current = Get-MdWindowsIdentity $File $Pin
    $desired = Get-MdVersion $Release.Version
    $entry = $Release.Files[$script:Exe]
    if ($desired -eq $current -and -not $Rollback) {
        Assert-MdPayload $File $entry
        return '当前已是同一正式版本。'
    }
    if (($Rollback -and $desired -ge $current) -or (-not $Rollback -and $desired -le $current)) {
        throw '更新要求版本更高，回退须明确选择更早的正式标签。'
    }
    Assert-MdPath $File -Writable
    $lock = [IO.FileStream]::new("$File.update.lock", [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite,
        [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
    $stage = "$File.$([guid]::NewGuid().ToString('N')).exe"
    $owned = $false
    try {
        Receive-MdBytes $Release.Tag $script:Exe $entry.Size $stage
        $owned = $true
        Publish-MdWindows $File $stage $before $entry $desired $Pin
        return "已核验 Windows 正式版 $($Release.Tag)。"
    } finally {
        try { if ($owned) { Remove-MdTemporary $stage } } finally { $lock.Dispose() }
    }
}

# Android SDK

function Get-MdSdk([string] $Root, [string] $Tools, [string] $Java, [switch] $ListOnly) {
    if (-not $Root) { throw '请用 -SdkRoot 明确指定受信任的 Android SDK。' }
    Assert-MdPath $Root -Directory
    $sdk = @{ Adb = [IO.Path]::Combine($Root,'platform-tools','adb.exe') }
    if (-not $ListOnly) {
        $null = Get-MdVersion $Tools
        $path = [IO.Path]::Combine($Root,'build-tools',$Tools)
        $sdk.Aapt = [IO.Path]::Combine($path,'aapt.exe')
        $sdk.Signer = [IO.Path]::Combine($path,'lib','apksigner.jar')
        if ([IO.Path]::GetFileName($Java) -ine 'java.exe') { throw '请用 -JavaExe 指定可信 JDK 的 java.exe。' }
        $sdk.Java = $Java
    }
    foreach ($file in $sdk.Values) { Assert-MdPath $file }
    return $sdk
}

function Invoke-MdTool([string] $Program, [string[]] $Arguments, [string] $Purpose, [string] $Destination = '') {
    Assert-MdPath $Program
    $start = [Diagnostics.ProcessStartInfo]::new($Program)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WorkingDirectory = [IO.Path]::GetDirectoryName($Program)
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($key in @('ADB_SERVER_SOCKET','ANDROID_ADB_SERVER_ADDRESS','ANDROID_ADB_SERVER_PORT','ANDROID_SERIAL',
            'JAVA_TOOL_OPTIONS','_JAVA_OPTIONS','JDK_JAVA_OPTIONS','CLASSPATH')) { $null = $start.Environment.Remove($key) }
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $timeout = [Threading.CancellationTokenSource]::new([timespan]::FromMinutes(5))
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $start
    $created = $false
    $complete = $false
    $sink = $null
    try {
        if (-not $process.Start()) { throw '无法启动本机工具。' }
        $errors = $process.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null,$timeout.Token)
        if ($Destination) {
            $cap = 2GB - 1
            $sink = [IO.FileStream]::new($Destination,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
            $created = $true
        } else {
            $cap = 8MB
            $sink = [IO.MemoryStream]::new()
        }
        $source = $process.StandardOutput.BaseStream
        $buffer = [byte[]]::new(131072)
        while (($n = $source.ReadAsync($buffer,0,$buffer.Length,$timeout.Token).GetAwaiter().GetResult()) -gt 0) {
            if ($sink.Length + $n -gt $cap) { throw '工具输出超过上限。' }
            $sink.Write($buffer,0,$n)
        }
        $null = $process.WaitForExitAsync($timeout.Token).GetAwaiter().GetResult()
        $null = $errors.WaitAsync($timeout.Token).GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw '外部工具失败。' }
        $complete = $true
        if (-not $Destination) { return [Text.Encoding]::UTF8.GetString($sink.ToArray()).Trim() }
    } catch { throw "$Purpose 失败或超时，请检查 SDK 和设备连接，安装状态需复核。" }
    finally {
        if ($sink) { $sink.Dispose() }
        $timeout.Dispose()
        $process.Dispose()
        if ($created -and -not $complete) { Remove-MdTemporary $Destination }
    }
}

function Assert-MdSerial([string] $Id) {
    if ($Id -cnotmatch '\A[A-Za-z0-9_\[][A-Za-z0-9_.:%\[\]-]{0,191}\z') { throw '设备序列号无效。' }
}

function Get-MdDevices([hashtable] $Sdk) {
    $listing = Invoke-MdTool $Sdk.Adb @('devices','-l') '读取设备列表'
    if ($listing -cnotmatch '\AList of devices attached') { throw 'ADB 未返回有效设备列表。' }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($line in ($listing -split '\r?\n' | Select-Object -Skip 1)) {
        if (-not $line.Trim()) { continue }
        if ($line -cnotmatch '^\s*(\S+)\s+(\S+)(?:\s|$)') { throw 'ADB 设备条目不完整。' }
        $id = $Matches[1]
        $state = $Matches[2]
        Assert-MdSerial $id
        if (-not $seen.Add($id)) { throw 'ADB 序列号有冲突。' }
        $transport = if ($line -match '\busb:') { 'USB' }
            elseif ($id -match ':\d+$|_adb-tls-connect') { '无线 / TCP' }
            else { 'ADB' }
        [pscustomobject]@{ Serial = $id; Connection = $transport; State = $state }
    }
}

function Invoke-MdAdb([hashtable] $Sdk, [string] $Id, [string[]] $Arguments, [string] $Purpose, [string] $Destination = '') {
    Assert-MdSerial $Id
    return Invoke-MdTool $Sdk.Adb (@('-s',$Id) + $Arguments) $Purpose $Destination
}

function Get-MdApkIdentity([hashtable] $Sdk, [string] $File, [string] $Pin) {
    Assert-MdPin $Pin
    $signature = Invoke-MdTool $Sdk.Java @('-Xmx512m','-Duser.language=en','-Duser.country=US',
        '-jar',$Sdk.Signer,'verify','--verbose','--print-certs',$File) 'APK 验签'
    $certs = [regex]::Matches($signature,'(?m)^Signer #([0-9]+) certificate SHA-256 digest:[ \t]*([0-9a-fA-F]{64})[ \t]*\r?$')
    if ($certs.Count -ne 1 -or $certs[0].Groups[1].Value -cne '1' -or $certs[0].Groups[2].Value -ine $Pin -or
        $signature -cnotmatch '(?m)^Verified using v(?:2|3|3\.1) scheme [^\r\n]*:[ \t]*true[ \t]*\r?$') {
        throw 'Android 应用签名方案或签名证书与信任锚不符。'
    }
    $summary = Invoke-MdTool $Sdk.Aapt @('dump','badging',$File) '读取 Android 包身份'
    if ($summary -cmatch '(?m)^application-debuggable' -or $summary -cnotmatch "(?m)^native-code:.*'arm64-v8a'" -or
        $summary -cnotmatch "(?m)^package: name='studio\.mousedraw' versionCode='([1-9][0-9]{0,9})' versionName='([^']+)'") {
        throw '仅允许独立的 arm64 正式包 studio.mousedraw。'
    }
    $code = [long]$Matches[1]
    $number = $Matches[2]
    $null = Get-MdVersion $number
    if ($code -gt 2100000000) { throw 'Android 版本代码越界。' }
    return @{ Code = $code; Version = $number; Hash = Get-MdHash $File }
}

function Assert-MdAndroidClosed([hashtable] $Sdk, [string] $Id) {
    $state = Invoke-MdAdb $Sdk $Id @('get-state') '检查设备状态'
    if ($state -cne 'device') { throw '设备离线或未授权。' }
    $names = Invoke-MdAdb $Sdk $Id @('shell','ps','-A','-o','NAME') '检查运行状态'
    if ($names -cnotmatch '\ANAME[ \t]*\r?\n' -or $names -cmatch '(?m)^[ \t]*studio\.mousedra(?:w(?::\S+)?)?[ \t]*\r?$') {
        throw '请先保存并正常关闭 Android 应用，且确保可以查询进程。'
    }
}

function Get-MdInstalled([hashtable] $Sdk, [string] $Id, [string] $Folder, [string] $Pin, [switch] $AfterAttempt) {
    # A read-only check after an ambiguous install can still inspect the
    # package if the OS relaunched it. It never authorizes an installation.
    if (-not $AfterAttempt) { Assert-MdAndroidClosed $Sdk $Id }
    $abis = Invoke-MdAdb $Sdk $Id @('shell','getprop','ro.product.cpu.abilist64') '核对设备架构'
    if (($abis -split ',') -cnotcontains 'arm64-v8a') { throw '设备不支持 arm64-v8a。' }
    $reply = Invoke-MdAdb $Sdk $Id @('shell','pm','path',$script:AppId) '读取正式版安装位置'
    if ($reply -cnotmatch '\Apackage:(/data/app/(?:[A-Za-z0-9_~+=-][A-Za-z0-9._~+=-]*/)+base\.apk)\z') {
        throw '未找到独立正式版，或当前使用拆分包。请保留原有安装。'
    }
    $remote = $Matches[1]
    $local = [IO.Path]::Combine($Folder, "$([guid]::NewGuid().ToString('N')).apk")
    Invoke-MdAdb $Sdk $Id @('exec-out','cat',$remote) '读取已安装 APK' $local
    try {
        Assert-MdPath $local
        $read = [IO.File]::OpenRead($local)
        try { return Get-MdApkIdentity $Sdk $local $Pin }
        finally { $read.Dispose() }
    }
    finally { Remove-MdTemporary $local }
}

# Android batch

function Assert-MdSelection([string[]] $Ids) {
    if (-not $Ids -or $Ids.Count -gt 32) { throw '请用 -Serial 明确指定 1 至 32 台设备。' }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($id in $Ids) {
        Assert-MdSerial $id
        if (-not $seen.Add($id)) { throw '请勿重复指定同一台设备。' }
    }
}

function Install-MdBatch(
    [hashtable] $Sdk, [string[]] $Ids, [hashtable] $Release, [string] $Folder, [string] $Package, [bool] $Explicit
) {
    Assert-MdSelection $Ids
    Assert-MdPath $Package
    # Keep the exact verified bytes in place while Java, aapt and adb open
    # the APK separately, across every device in this batch.
    $read = [IO.File]::OpenRead($Package)
    try { Invoke-MdBatch $Sdk $Ids $Release $Folder $Package $Explicit }
    finally { $read.Dispose() }
}

function Invoke-MdBatch(
    [hashtable] $Sdk, [string[]] $Ids, [hashtable] $Release, [string] $Folder, [string] $Package, [bool] $Explicit
) {
    $entry = $Release.Files[$script:Apk]
    $pin = $Release.AndroidCert
    Assert-MdPayload $Package $entry
    $candidate = Get-MdApkIdentity $Sdk $Package $pin
    if ($candidate.Code -ne $Release.Code -or $candidate.Version -cne $Release.Version -or $candidate.Hash -cne $entry.Hash) {
        throw 'Android 包与签名清单中的版本或内容不符。'
    }
    $devices = @(Get-MdDevices $Sdk)
    $blocked = $false
    $jobs = foreach ($id in $Ids) {
        $status = 'Pending'
        $detail = '等待安装'
        $before = $null
        try {
            $selected = @($devices | Where-Object { $_.Serial -ceq $id })
            if ($selected.Count -ne 1 -or $selected[0].State -cne 'device') { throw '设备离线、未授权或未连接。' }
            $before = Get-MdInstalled $Sdk $id $Folder $pin
            if ($candidate.Code -eq $before.Code -and $candidate.Hash -ceq $before.Hash) {
                $status = 'Current'
                $detail = '设备已安装同一签名包，未作更改。'
            } elseif ($candidate.Code -le $before.Code) {
                throw '拒绝覆盖同版本或降级。回退需使用同证书、版本代码更高的正式回退包。'
            } elseif (-not $Explicit -and (Get-MdVersion $candidate.Version) -lt (Get-MdVersion $before.Version)) {
                throw '版本名称较早。请核对高版本代码回退包后显式指定标签。'
            }
        } catch {
            $blocked = $true
            $status = 'Blocked'
            $detail = $_.Exception.Message
        }
        @{ Id = $id; Before = $before; Status = $status; Detail = $detail }
    }
    foreach ($job in $jobs) {
        $id = $job.Id
        if ($job.Status -eq 'Pending' -and $blocked) {
            $job.Status = 'Skipped'
            $job.Detail = '其他设备预检失败，整批未安装。'
        } elseif ($job.Status -eq 'Pending') {
            $started = $false
            try {
                $latest = Get-MdInstalled $Sdk $id $Folder $pin
                if ($latest.Hash -cne $job.Before.Hash) { throw '预检后应用有变化。' }
                Assert-MdPayload $Package $entry
                Assert-MdAndroidClosed $Sdk $id
                $started = $true
                $reply = Invoke-MdAdb $Sdk $id @('install','-r',$Package) '保留数据安装'
                if ($reply -cnotmatch '(?m)^Success[ \t]*\r?$' -or $reply -match 'Failure|Error') {
                    throw '设备未报告安装成功。'
                }
                $after = Get-MdInstalled $Sdk $id $Folder $pin
                if ($after.Hash -cne $candidate.Hash -or $after.Code -ne $candidate.Code) { throw '安装后复核未通过。' }
                $job.Status = 'Updated'
                $job.Detail = "已通过保留数据安装和签名复核，版本 $($candidate.Version)。"
            } catch {
                $reason = $_.Exception.Message
                $job.Status = 'Blocked'
                $job.Detail = $reason
                if ($started) {
                    $job.Status = 'VerifyDevice'
                    $job.Detail = "安装结果无法确认。请手动核实设备，切勿清除数据。$reason"
                    try {
                        $found = Get-MdInstalled $Sdk $id $Folder $pin -AfterAttempt
                        if ($found.Hash -ceq $job.Before.Hash -and $found.Code -eq $job.Before.Code) {
                            $job.Status = 'Retained'
                            $job.Detail = "重新核查时仍是原签名包 $($found.Version)。请先检查工程和备份。$reason"
                        } elseif ($found.Hash -ceq $candidate.Hash -and $found.Code -eq $candidate.Code) {
                            $job.Status = 'VerifiedAfterError'
                            $job.Detail = "已核实目标签名包 $($found.Version) 在设备上。安装过程有异常，请检查工程。$reason"
                        }
                    } catch {
                        # A lost transport or foreign certificate must never
                        # trigger retry, uninstall, downgrade or data removal.
                    }
                }
            }
        }
        [pscustomobject]@{ Serial = $id; Status = $job.Status; Detail = $job.Detail }
    }
}

function Update-MdAndroid(
    [hashtable] $Release, [hashtable] $Sdk, [string[]] $Ids, [string] $Pin, [bool] $Explicit
) {
    Assert-MdPin $Pin
    if ($Release.AndroidCert -ine $Pin) { throw '清单与 Android 独立信任锚不符。' }
    $parent = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath())
    Assert-MdPath $parent -Directory
    $folder = [IO.Directory]::CreateTempSubdirectory('md-update-').FullName
    $package = [IO.Path]::Combine($folder,$script:Apk)
    $owned = $false
    try {
        Assert-MdPath $folder -Directory
        Receive-MdBytes $Release.Tag $script:Apk $Release.Files[$script:Apk].Size $package
        $owned = $true
        $report = @(Install-MdBatch $Sdk $Ids $Release $folder $package $Explicit)
        foreach ($result in $report) {
            Write-Output "$($result.Serial) [$($result.Status)] $($result.Detail)"
        }
        if (@($report | Where-Object { $_.Status -notin @('Current','Updated') }).Count -ne 0) {
            throw '部分设备需要复核，切勿卸载或清除数据。回退需同签名且版本代码更高的正式包。'
        }
    } finally {
        if ($owned) { Remove-MdTemporary $package }
        Assert-MdPath $folder -Directory
        [IO.Directory]::Delete($folder, $false)
    }
}

function Invoke-MdMain {
    if (-not $IsWindows) { throw '本工具仅适用于 Windows 上的 PowerShell 7.4 或更高版本。' }
    if ($Action -eq 'ListAndroid') {
        $sdk = Get-MdSdk $SdkRoot $BuildToolsVersion '' -ListOnly
        Get-MdDevices $sdk
        return
    }
    if ($Version) {
        if ($Version -cnotmatch '\Av') { throw '请指定 vX.Y.Z 正式标签。' }
        $null = Get-MdVersion $Version.Substring(1)
    }
    if ($Action -eq 'RollbackWindows' -and -not $Version) { throw 'Windows 回退必须明确指定较早的正式标签。' }
    if ($Action -ne 'Check' -and (-not $SavedAndClosed -or -not $BackedUpAndExported)) {
        throw '安装前请完整备份并导出旧库，保存所有工程并关闭应用，再明确提供 -BackedUpAndExported 和 -SavedAndClosed。无法确认所有修改已持久保存时，必须退出更新。'
    }
    if ($Action -ne 'Check') {
        Write-Warning '工具无法读取工程的保存状态，不会代为备份，也不能保证回滚。无法确认所有修改已持久保存时，请立即退出更新。'
    }
    if ($Action -eq 'UpdateAndroid') {
        Assert-MdSelection $Serial
        Assert-MdPin $AndroidCertificateSha256
    }
    $release = Get-MdRelease $Version $CertificateSha256
    switch ($Action) {
        'Check' {
            [pscustomobject]@{
                VerifiedTag = $release.Tag; Commit = $release.Commit
                AndroidCode = $release.Code; AndroidCert = $release.AndroidCert
            }
        }
        'UpdateAndroid' {
            $sdk = Get-MdSdk $SdkRoot $BuildToolsVersion $JavaExe
            Update-MdAndroid $release $sdk $Serial $AndroidCertificateSha256 ([bool]$Version)
        }
        'UpdateWindows' { Update-MdWindows $release $CertificateSha256 $WindowsExe $false }
        'RollbackWindows' { Update-MdWindows $release $CertificateSha256 $WindowsExe $true }
        default { throw '未知操作。' }
    }
}

# Dot sourcing only loads definitions for the separate, offline test script.
if ($MyInvocation.InvocationName -ne '.') { Invoke-MdMain }
