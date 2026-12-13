# 清风清理 5.0.1 预发行版

本版面向 Windows x64 用户测试，包含托盘、可选登录自启、可选快速同步和 Everything 本机查询。安装本身不会开启自启或安装共用服务。建议先用可丢弃的文件测试，重要文件请另行备份。

## 已知风险和测试范围

- 安装包未数字签名。早期 5.0 开发版曾被 Microsoft Defender 隔离，检测名称为 Behavior:Win32/Persistence.A!ml，原因尚未确认。5.0.1 主程序、辅助工具和 MSI 在构建机按需扫描时未见新告警。扫描结果不能代替微软复核、独立审查或其他电脑上的运行测试。若遇安全提示，请停止安装或运行，保留防护并记录检测名称、版本和文件哈希。
- 已在 Windows 10 x64 验证界面切换、服务卸载确认框与取消操作、跨盘迁移与恢复、Everything 查询、NTFS 变化读取、安装条件和升级识别。服务读取测试使用已安装的 5.0.0 服务。未完成干净 Windows 10 / 11 环境的实际升级、重启、授权取消及完整卸载循环。请勿将此预发行版作为唯一的文件备份或恢复手段。
- 暂存不会马上腾出空间。永久删除无法由清风撤销。卸载保留本地数据与恢复区，卸载前请先检查恢复区。在上一个版本启用过服务的用户，升级不会自动替换已部署的服务副本。

## 共享电脑

快速同步是独立的系统服务。卸载它会影响所有账户，清风会在设置中再次确认。若没有其他用户需要它，请先从清风设置卸载辅助服务，然后退出清风并卸载主程序。若其他账户仍需使用服务，请先关掉本人登录自启并退出清风，再在安装包所在目录运行下列命令，仅卸载当前账户的程序，明确保留共享服务。保留的服务会继续随系统启动。

~~~powershell
msiexec.exe /x ".\QingFeng-5.0.1-Full-x64.msi" QFKEEPSHARED=1
~~~

## 构建和校验

本次打包工具使用 Windows x64 上的 CPython 3.12 标准库 msilib、简体中文代码页和 Windows Installer。前端需要 Node.js，后端需要 Rust 和 Windows 的 Tauri 构建环境。先按锁文件构建，在项目根目录执行下列命令。新包生成在本地 .tools 目录，打包不安装软件。自建包的包标识和时间戳会变化，请使用发行页的校验文件核对下载的原始 MSI。

~~~powershell
.\build.ps1 -Test
$package = python -X utf8 packaging\build_msi.py
python -X utf8 packaging\verify_msi.py $package
.\packaging\test_msi.ps1 -Artifact $package
Get-FileHash -LiteralPath $package -Algorithm SHA256
~~~
