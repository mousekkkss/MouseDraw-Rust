# 云端构建、签名与发布

当前目标为 1.0.0，开发分支仍为预览版。发布、覆盖安装和工程迁移分别确认。普通推送只运行检查，不会签正式包、不接触设备、也不会发布更新。

## 预览渠道

从 [Native builds](../.github/workflows/native.yml) 选择 Windows、Android、双端或仅安卓桥接测试。check 执行测试，preview 构建独立预览。勾选 diagnostics 会编入[本机诊断面板](diagnostics.md)，启动时仍然关闭。需要核对对应提交的全部测试和打包任务均完成。

- Windows 预览包含 x64 程序、便携压缩包、当前用户安装包和校验表。使用单独的预览目录与程序标记。
- Android 普通预览的包名为 `studio.mousedraw.rust.preview`。临时签名可能随构建改变。安装提示签名冲突时，保留已有应用及数据，使用下面的并排方案。
- 要与旧预览并排安装，手动选择 `preview` 和 `android` 或 `both`，勾选 `side_by_side`，发起**新运行**。包名为 `studio.mousedraw.rust.preview.r<运行编号>`，APK 文件名也带完整编号。桌面名称 MouseDraw R 加末五位，仅用于区分图标。重跑同一编号会复用包名。每个新实例有独立工程和恢复目录，首次启动不会自动读入旧应用的数据。正式渠道、更新器、离线验收包都不使用这一选项。
- 如需转移旧预览工程，先等最新画面保存完成。在旧预览图库选择工程并点「… → 导出原文件」，在系统文件选择器用新文件名保存，等外部副本回读核对完成。尚未入库的草稿可用「常用 → 保存副本到设备」保存当前文档。新实例在图库点「导入」选取 MDS 文件，再重开检查图层和最新笔迹。导出原文件保留原文件内已有的记录，新建副本不继承撤销历史。请保留原件。
- 普通双端预览包在 Actions 内保留两天。独立离线验收包默认不留存，构建时显式选择保留才会存放一天。下载预览包时需要登录有权访问仓库的 GitHub 账号。不要将开发产物用于正式更新。

## 正式发布的前置条件

[Approved release](../.github/workflows/release.yml) 仅供发布维护者手动触发。只有原仓库 main 分支的指定提交可以进入正式流程。发布前核验旧版备份、历史与恢复、兼容导出、真实设备绘画和长时间压力表现，记录[验收范围](acceptance.md)。没有获得正式签名、发布和对应凭据的使用授权时，不得配置密钥或运行正式流程。

1. 稳定版本写入 Cargo 工作区和锁文件。手动输入相符的 vX.Y.Z 与严格递增的 Android 版本代码。每个 Windows 文件版本分量均不得超过 65535。正式 Android 包名为 studio.mousedraw，必须使用已有应用签名证书。
2. 仓库变量 MD_ACCEPTED_COMMIT 填已通过验收的完整提交。MD_ANDROID_FLOOR 填已经发布或安装的最高正式版本代码，包括其他渠道。旧版基线为 62。另由可信渠道核实 MD_ANDROID_CERT_SHA256 和 MD_WINDOWS_CERT_SHA256 两个证书指纹，均为 64 位小写十六进制。
3. 预先创建下表中的受保护环境，仅允许 main 分支，要求独立审阅并禁止自我批准。不要依赖引用未配置的环境时的默认行为。发布维护者在相应环境中把批准变量设为本次验收提交。环境、变量和密钥的边界参见 [GitHub 部署环境](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments)与[工作流安全](https://docs.github.com/en/actions/reference/security/secure-use)。
4. 再次核对 main 当前提交、版本、构建脚本和已固定的依赖。普通测试、编译和制包任务不接收签名密钥。仅在各自的签名步骤注入受保护的 Secrets，发布任务单独申请仓库写权限。

|环境|批准变量|仅此环境中的 Secrets|
|---|---|---|
|mousedraw-android-signing|MD_APPROVED_ANDROID|MD_ANDROID_KEYSTORE_BASE64、MD_ANDROID_ALIAS、MD_ANDROID_STORE_PASS、MD_ANDROID_KEY_PASS|
|mousedraw-windows-signing|MD_APPROVED_WINDOWS|MD_WINDOWS_PFX_BASE64、MD_WINDOWS_PFX_PASSWORD|
|mousedraw-publish|MD_PUBLISH_COMMIT|不使用私钥|

只使用批准的既有凭据。Base64 仅用于传输。禁止在仓库文件、命令输入、普通变量、日志、截图或产物中存放私钥和密码。若证书使用硬件或远程签名且不可导出，需要接入对应授权签名服务，保持证书校验，不可自行生成替代身份。

## 从通过验收到可下载版本

- 全工作区检查、离线更新测试、Windows release 测试和双端候选构建全部成功后才可签名。候选程序与 APK 的摘要由编译任务分别传递。Android 构建阶段不配置正式密钥，签名前再检查无已有签名、ARM64 内容、应用 ID、版本及对齐。
- [Android 签名](../tools/release_android.py)在临时目录内使用已有密钥，密码通过环境交给 [apksigner](https://developer.android.com/tools/apksigner)。验证 v2、v3、唯一签名证书、包名和内容，交付 SHA-256。签名或检查失败时不进入下一阶段。
- [Windows 签名](../tools/sign-release.ps1)核对原始构建摘要、PE 身份和 APK 摘要。通过 [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) 给主程序及安装程序签名、加时间戳并检查信任链。检查便携包内唯一的 EXE 与已签名程序逐字节一致。使用 [SignedCms](https://learn.microsoft.com/en-us/dotnet/api/system.security.cryptography.pkcs.signedcms.computesignature) 对四个安装产物的清单签名，再调用更新工具的验证代码复查。
- [发布步骤](../tools/publish_release.py)检查最终校验表与所有内容，创建带自动更新说明的[发布草稿](https://docs.github.com/en/rest/releases/releases)。上传四个安装文件、JSON 清单、独立 CMS 签名和校验表。核对每项[远程文件](https://docs.github.com/en/rest/releases/assets)的名称、长度、状态及 SHA-256，再次核对草稿、目标提交和当前 main，最后将草稿公开为最新版本。
- 正式流程的中间产物仅留存一天。公开仓库中的 Actions 产物应按照公开文件处理。只有正式 Releases 下的已验证清单可供[本地更新器](update.md)使用。签名授权需考虑签名包在发布前已进入工作流产物的时间窗口。

## 失败与回退

发布前失败时停止并检查草稿，保留此前的正式版本。重复标签、同版本草稿、提交改变、文件清单变化或校验失败都会阻止提交发布请求。若最后一次请求后失联，先确认 GitHub 的实际状态。不要直接覆盖已有发布或强制移动标签。完成发布后更新 Android 版本代码基线，并移除该提交的批准变量。

Windows 可按更新工具的回退流程核对旧签名包。Android 更新异常时先核对设备现有包和数据。需要回退代码时用原签名及更高版本代码重新构建并通过相同验收流程。不得通过卸载清数据或强制降级恢复。更换程序无法撤销已经发生的数据格式迁移，独立工程备份必须保留。

[离线检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52700246551)涵盖模拟发布 API、清单篡改、测试安装包、设备断连及文件替换恢复。尚未使用正式密钥、实际证书链、生产发布接口或真实设备覆盖安装。
