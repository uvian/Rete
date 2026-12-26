; Rete Windows x64 安装向导脚本（Inno Setup 7 现代化简体中文明暗自适应样式）
; 一键打包：powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
; 手动编译："D:\Software\Inno Setup 7\ISCC.exe" packaging\inno\Rete.iss

#ifndef MyAppName
  #define MyAppName "Rete"
#endif

#ifndef MyAppVersion
  #define MyAppVersion "0.1.10"
#endif

#ifndef MyAppPublisher
  #define MyAppPublisher "Rete"
#endif

#ifndef MyAppExeName
  #define MyAppExeName "Rete.exe"
#endif

#ifndef SourceExe
  #define SourceExe "D:\Cache\limes\cargo-target\release\limes-desktop.exe"
#endif

#ifndef OutputDir
  #define OutputDir "D:\Cache\limes\releases"
#endif

#ifndef OutputBaseFilename
  #define OutputBaseFilename "Rete_" + MyAppVersion + "_x64-setup"
#endif

#ifndef ChineseIslFile
  #define ChineseIslFile "compiler:Languages\ChineseSimplified.isl"
#endif

[Setup]
; 固定 AppId，确保未来各版本覆盖升级自动识别并原位更新（绝不触碰数据目录）
AppId={{9E7B3A42-6F1D-4C8E-B5A2-7D31E8C4F209}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppComments=纯离线局域网加密即时通讯与高速文件传输工具
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppVersion}
VersionInfoDescription={#MyAppName} 安装程序

; 64 位原生模式 + 非管理员友好（无 UAC 弹窗；默认 {autopf}\Rete 即 %LOCALAPPDATA%\Programs\Rete，亦可自选任意目录）
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#MyAppName}
DisableDirPage=no
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
UsePreviousAppDir=yes

; 覆盖升级时自动优雅关闭旧版 Rete，绝不触碰 D:\LimesData 或 %APPDATA%\Limes 数据目录
CloseApplications=yes
CloseApplicationsFilter=*.exe
RestartApplications=no

; Inno Setup 7 原生明暗自适应现代向导（自动跟随 Windows 11 系统浅色/深色主题）
WizardStyle=modern dynamic
WizardImageFile=assets\wizard-side-light.png
WizardImageFileDynamicDark=assets\wizard-side-dark.png
WizardSmallImageFile=assets\wizard-small.png
WizardSmallImageFileDynamicDark=assets\wizard-small.png
WizardImageStretch=yes
WizardImageBackColor=#f4f6fa
WizardImageBackColorDynamicDark=#17191f
SetupIconFile=..\..\apps\desktop\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName},0
UninstallDisplayName={#MyAppName}
ChangesAssociations=yes
ShowLanguageDialog=no

; 输出与高压缩设置
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "chinesesimplified"; MessagesFile: "{#ChineseIslFile}"

[Messages]
chinesesimplified.WelcomeLabel1=欢迎使用 [name] 安装向导
chinesesimplified.WelcomeLabel2=即将在您的电脑上安装 [name/ver]。%n%nRete 是一款纯离线局域网加密通讯与高速文件传输工具，覆盖升级将完整保留您的聊天记录与个人设置。%n%n建议在继续前关闭正在运行的其他程序，然后点击“下一步”继续。
chinesesimplified.FinishedHeadingLabel=[name] 已安装完成
chinesesimplified.FinishedLabel=安装向导已成功将 [name] 安装至您的电脑，可通过开始菜单或桌面快捷方式启动。

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"; IconIndex: 0; Comment: "Rete 局域网离线协作"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"; IconIndex: 0; Comment: "Rete 局域网离线协作"; Tasks: desktopicon

[Code]
const
  SHCNE_ASSOCCHANGED = $08000000;
  SHCNF_IDLIST = $0000;

procedure SHChangeNotify(wEventId: LongInt; uFlags: Cardinal; dwItem1, dwItem2: LongInt);
  external 'SHChangeNotify@shell32.dll stdcall';

procedure RefreshShellIconCache;
begin
  SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, 0, 0);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    RefreshShellIconCache;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RefreshShellIconCache;
end;

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "立即启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent
