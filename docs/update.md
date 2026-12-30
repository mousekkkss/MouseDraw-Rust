# 手动检查、更新和回退

`tools/update-mousedraw.ps1` 在 Windows 的 PowerShell 7.4 或更新版本中运行。它面向已经安装的签名正式版。开发构建、预览安装包和旧版项目仍使用原来的工作流。工具不会创建计划任务、记住设备、启动应用或接管工程文件。

**先完整备份并导出旧库，在独立位置验证备份能打开。** 请保存所有工程，等待文件写入和系统保存对话框完成，再正常退出准备更新的 Windows 程序和 Android 应用。无法确认所有修改已持久保存时，必须退出更新。请先正常打开当前版本恢复、另存并复核。

确认完成后才使用 `-BackedUpAndExported` 和 `-SavedAndClosed`。这两个开关是使用者的明确确认。工具只检查程序进程和安装文件，无法判断工程是否完整保存，也不会代为备份。回退程序版本不会回退已经升级的数据。请保留升级前的备份。

## 检查正式版本

从可信的独立渠道核对脚本本身及发布签名证书的 **SHA-256** 指纹。选取证书 DER 的 SHA-256，写成 64 位连续十六进制字符。Windows 证书管理器中常见的 SHA-1 指纹长度不同。请勿把下载地址上的未知证书或待验证清单中的值用作信任锚。没有可信指纹或没有已签正式发布时，请停止操作。

在仓库根目录下的 PowerShell 会话运行下列命令。示例中的变量由使用者输入，不写入偏好或凭据库。

```powershell
$tool = '.\tools\update-mousedraw.ps1'
$pin = Read-Host '发布签名证书的 SHA-256'
& $tool -CertificateSha256 $pin
& $tool -CertificateSha256 $pin -Version v1.0.0
```

示例标签仅演示格式。默认 `Check` 查询 [正式发布接口](https://api.github.com/repos/mousekkkss/MouseDraw-Rust/releases/latest)。显式指定 `-Version vX.Y.Z` 时只查询对应正式标签。默认检查不下载 EXE、APK 或工程，也不扫描设备。输出是已验证的版本、提交标识、Android 版本代码和证书摘要。应用文件仍需在所选平台安装前单独核实。

- 工具只接受固定仓库、固定名称与 HTTPS 下载地址。资源允许一次跳转到受限的 GitHub 发布资源域。拒绝草稿、预发布、非正式标签、缺件和重复名称。[GitHub 发布资源接口](https://docs.github.com/en/rest/releases/assets)说明了资源重定向行为。
- `mousedraw-update.json` 是无 BOM 的 UTF-8 文件，`mousedraw-update.p7s` 是针对原始字节的二进制 CMS 分离签名。验证唯一签名人的 SHA-256 签名、独立指定的证书指纹、代码签名扩展用途、数字签名用途及系统证书链，在线检查非根证书吊销状态。系统证书服务可能连接证书机构。无法验证时停止。参阅 [SignedCms 验签](https://learn.microsoft.com/en-us/dotnet/api/system.security.cryptography.pkcs.signedcms.checksignature)。
- 清单 `schema` 为 1，包含三段版本、40 位小写十六进制提交标识、Android 包名 `studio.mousedraw`、正整数版本代码及小写证书 SHA-256。文件清单仅含 `MouseDraw-Rust.exe`、`MouseDraw-Rust-Android-arm64.apk`、`MouseDraw-Rust-Windows-x64-portable.zip`、`MouseDraw-Rust-Windows-x64-setup.exe` 四项。每项提供字节数及小写 SHA-256。下载的文件必须同时满足发布资源大小和签名清单摘要。
- 如果发布者更换证书或旧证书已过期，工具会拒绝不符合当前策略的版本。请先核实发布者的正式迁移说明，不要关闭系统安全检查。

## Windows x64

```powershell
& $tool -Action UpdateWindows -CertificateSha256 $pin -BackedUpAndExported -SavedAndClosed

$program = Read-Host '已安装正式版 MouseDraw-Rust.exe 的完整路径'
& $tool -Action UpdateWindows -WindowsExe $program -CertificateSha256 $pin -BackedUpAndExported -SavedAndClosed
& $tool -Action RollbackWindows -WindowsExe $program -Version v1.0.0 -CertificateSha256 $pin -BackedUpAndExported -SavedAndClosed
```

默认路径为 `%LOCALAPPDATA%\Programs\MouseDraw-Rust\MouseDraw-Rust.exe`。仅替换现有主程序。自定义目标必须在可信、仅授权用户可写的本机固定磁盘目录内，使用规范绝对路径。请避免在共享可写目录以提升权限运行。若遇只读、重解析点、运行中的同名程序、更新锁、内容变化、签名或版本不符，请停止并核实来源。

现有文件和下载文件均须有与发布清单同证书的有效嵌入式 [Authenticode 签名](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.security/get-authenticodesignature)，并符合 x64、产品名、原始文件名、三段产品版本、四段文件版本及正式构建标志。相同版本仅接受完全相同的字节。升级要求更高版本。回退需要指定旧标签，仍需完成相同验证，需要网络。

下载文件写入安装目录内的随机新文件。替换前再核对原件状态和程序进程。通过 [File.Replace](https://learn.microsoft.com/en-us/dotnet/api/system.io.file.replace) 在同卷替换并保留临时旧副本，完成后复核签名和字节。若替换后验证失败，在旧副本和现状可确认时恢复旧文件。若发生外部竞争、进程重新启动、断电或磁盘异常，自动恢复可能无法完成。请勿启动来源未确定的程序。保留安装目录中的 `.previous` 文件及独立备份，再核查签名和内容。

## Android arm64

使用可信 Android SDK、Platform Tools、Build Tools 和 JDK。默认 Build Tools 为 `36.0.0`，可用 `-BuildToolsVersion` 选择已安装的三段正式版本。工具不会下载 SDK、自动配对、连接任意地址或启用调试。请先在设备上授权本机 USB 调试或自行完成无线调试配对。参阅 [Android 调试桥](https://developer.android.com/tools/adb)。

```powershell
$sdk = Read-Host '可信 Android SDK 的绝对路径'
& $tool -Action ListAndroid -SdkRoot $sdk

$java = Read-Host 'JDK 的 java.exe 绝对路径'
$apkPin = Read-Host 'Android 正式签名证书的独立 SHA-256 指纹'
$devices = @((Read-Host '从列表复制第一台设备的 Serial'))
# 多台时逐一追加，逐项核对
# $devices += Read-Host '再输入一台设备的 Serial'
& $tool -Action UpdateAndroid -SdkRoot $sdk -JavaExe $java -Serial $devices `
    -CertificateSha256 $pin -AndroidCertificateSha256 $apkPin -BackedUpAndExported -SavedAndClosed
```

- `ListAndroid` 只列出本机 ADB 可以看见的连接和状态。更新只使用 `-Serial` 明确列出的序列号，最多 32 台。多台请在同一 PowerShell 会话使用字符串数组。
- 对下载包和设备上的独立 `base.apk` 各自执行 [apksigner 验签](https://developer.android.com/tools/apksigner) 和 `aapt dump badging`。核对包名、ABI、正式构建、版本、签名方案及 Android 签名证书。仅临时读取程序包，不读取应用数据目录。拆分包、预览包、离线或未授权设备、运行中的应用和签名不一致均会阻止整批开始安装。
- 所有设备预检通过后逐台复核并执行 `adb -s <Serial> install -r <APK>`，要求保留应用数据。不会强制停止、卸载、清除数据或传入强制降级标记。安装后再次核实设备上的包。
- 同一版本代码仅允许完全相同的包。Android 回退需由发布者以同一证书签发**版本代码高于当前安装**的回退包。若版本名称更早，必须显式指定 `-Version vX.Y.Z`。
- 多台设备之间无法进行统一原子替换。参阅 [Android 安装会话](https://developer.android.com/reference/android/content/pm/PackageInstaller.Session)和[版本代码保护](https://developer.android.com/studio/publish/versioning)。部分失败时请先核查每台设备的版本及工程，再重试未完成的设备。工具无法保证自动回滚或恢复应用数据。

| 设备结果 | 后续处理 |
| --- | --- |
| `Updated` 或 `Current` | 已复核安装，或已存在同一包 |
| `Blocked` 或 `Skipped` | 条件不符或其他设备预检失败，该设备没有发起安装 |
| `Retained` | 安装出现异常，复查时仍是原签名包。请先打开核实工程和备份 |
| `VerifiedAfterError` | 命令出现异常，复查时目标签名包已经在设备上。请核实应用状态，无须立即重装 |
| `VerifyDevice` | 设备失联或无法确认当前包，先在设备上查看实际版本和工程 |

出现异常时，工具只重新读取已安装 APK，核对签名、身份、版本代码和完整摘要。复查只能说明当时的安装包状态。若设备仍在处理更新，请等待完成后再检视，不要卸载或清除数据。

## Windows 发布前校验

原生 Windows x64 MSVC 的 release 构建使用标准 Windows SDK 安装目录中最新的 x64 `rc.exe` 写入[版本资源](https://learn.microsoft.com/en-us/windows/win32/menurc/versioninfo-resource)。正常开发构建以预览版标识发布。设置 `MOUSEDRAW_OFFICIAL=1` 后，只有无后缀三段 Cargo 版本和原生 Windows x64 MSVC release 环境才能生成正式资源。该环境变量只决定资源，不提供签名。普通调试及非 Windows 构建不调用 SDK。

发行流水线可在签名前点入脚本，选择与构建对应的一条检查命令。`-Preview` 使用完整 Cargo 版本。正式检查严格要求三段版本。下列版本号均为示例。

```powershell
. .\tools\update-mousedraw.ps1
Assert-MdWindowsPe -File target/release/MouseDraw-Rust.exe -Version 1.0.0-alpha.1 -Preview
# 正式构建改用以下检查
# Assert-MdWindowsPe -File target/release/MouseDraw-Rust.exe -Version 1.0.0
```

检查成功无输出，失败抛错。工具核对 x64 可执行文件头、产品及文件版本字符串和四段数字、原始文件名、产品名和构建标志。发布者仍须签署正式版并核对签名后字节的摘要。实际更新不接受仅通过资源检查的未签名文件。

## 离线回归范围

`tools/test-update.ps1` 只供 Windows 云端回归。使用独立生成的清单、内存证书、临时文件和模拟设备，覆盖签名绑定、清单异常、安装前确认、进程与只读检查、目录联接、更新冲突、替换后回退、指定版退回及多台设备部分失败。网络、设备命令、操作系统信任查询和正式程序身份在测试中由固定响应替代。实际正式发布仍须另行完成在线证书链验证和双端签名安装验收。
