# 设备凭据与文字输入

目前只有 NovelAI 的 API 密钥使用设备凭据库。Rat 本地模型目录标识、局域网一次性配对码、工程元数据、预设和安卓应用签名均不使用这个存储位置。凭据库不读取旧应用数据，不发起网络请求，也没有明文文件后备方案。

## 保存、使用和清除

- 只有用户明确保存时才写入。输入去掉两端空白后，需为 1 至 8192 个可见 ASCII 字符，中间不含空格和换行。
- 查看是否已保存只检查固定文件名、文件类型、版本、服务标识和体积。这个状态不能证明系统目前可以解密，也不代表服务端接受此凭据。
- 工作台把凭据库句柄交给后台任务。调用方在需要使用凭据时读取，使用完释放。读取失败会保留文件，可以稍后重试或重新输入。
- 写入时先调用系统保护接口，再核验返回的密文能否还原当前内容。只有校验通过才写同目录临时文件，刷新文件后[原子替换旧记录](https://docs.rs/tempfile/3.27.0/tempfile/struct.NamedTempFile.html#method.persist)。写入失败不会退回明文保存。掉电后的持久性仍取决于操作系统及存储介质。
- 主动清除会移除此设备的记录，Android 同时请求移除专属密钥别名。应用不会撤销远端服务端的令牌。清除失败时应检查提示并重试，不保证介质级安全擦除或取消已开始的请求。

## Windows

程序在用户本地应用数据目录下单独建立凭据子目录，与工程、画笔及设置目录分开。通过 [CryptProtectData](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata) 和 [CryptUnprotectData](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptunprotectdata) 调用当前 Windows 账户的 DPAPI。使用禁止弹窗的标记，不启用整机共享。服务标识用于区分用途，不作为秘密。

DPAPI 依赖当前账户。其他以相同账户运行的进程可能有权解密该账户保护的记录，漫游账户的行为还受系统策略影响。程序不会在本地额外保存一份用于解开凭据的密码。

## Android

凭据文件位于应用的[免自动备份目录](https://developer.android.com/reference/android/content/Context#getNoBackupFilesDir())。首次显式保存时才请求 [Android Keystore](https://developer.android.com/privacy-and-security/keystore) 为当前应用创建专用的 AES-256 密钥。读取失败不会自动创建替代密钥。是否有硬件保护取决于设备。

系统提供者执行 AES/GCM/NoPadding。每次保存由系统[随机生成初始化向量](https://developer.android.com/reference/android/security/keystore/KeyGenParameterSpec.Builder#setRandomizedEncryptionRequired(boolean))，使用 12 字节向量、128 位认证标签和固定的用途标识。存储的内容包括格式版本、初始化向量和带认证标签的密文。清除只针对该服务的别名，与 APK 发布签名互不关联。

后台任务需要平台保护时才把当前线程接入 JVM，调用不持有 Activity 引用的提供者。临时字节数组使用后清除，平台异常转换为固定错误提示。无法使用系统保护时，绘画仍可离线工作。

## 接入工作台

- 用户输入框调用 `Editor::secret`，使用固定控件标识和由调用方管理的 `Zeroizing<String>`。布局、复制事件、撤销状态和候选浮层不需要真实字符。敏感编辑状态不跨图形重建恢复，Android 请求密码输入类型，Windows 关闭此输入框的输入法候选窗口。
- 对话框取消、关闭或保存成功时释放编辑缓冲区。界面应显示已保存状态，不自动将密钥读回输入框。
- `Vault::available()` 仅表明系统适配器已绑定。`has`、`load`、`save` 和 `remove` 为同步操作，应由后台工作池执行，克隆同一句柄得到的调用会串行处理。
- `Token` 无调试打印、自动复制或序列化实现。使用 `expose()` 借用令牌时由业务层限制认证目标，不得把它附在 Rat 请求、未验证的重定向、日志、诊断包、工程、同步包或用户偏好里。
- 系统键盘、剪贴板、网络客户库可能自行保留临时副本。缓冲区清理无法保证跨进程擦除，也无法保护已被控制的系统。

## 验证范围

合成测试覆盖无可用保护服务、异常路径、格式版本、内容上限、替换前验证失败、并发读写、主动删除和敏感框缓存。Windows 测试在临时目录使用合成令牌验证当前账户的 DPAPI 往返。JVM 测试使用临时生成的 AES 密钥验证同一编码器的保存、读取及损坏拒绝，不接触真实 Android 别名。上述用例不连接 AI 服务。Android Keystore 实机可用性、系统锁定、应用更新及厂商输入法行为仍需另行验证。
