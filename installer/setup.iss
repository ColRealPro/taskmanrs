; The installer. Build the app first, then: iscc installer\setup.iss
#define Out "..\target\release"
#define Exe Out + "\taskmanrs.exe"

[Setup]
AppId=TaskManRs
AppName=TaskManRs
AppVersion={#GetStringFileInfo(Exe, "ProductVersion")}
AppPublisher=TaskManRs
VersionInfoVersion={#GetVersionNumbersString(Exe)}
UninstallDisplayName=TaskManRs
UninstallDisplayIcon={app}\taskmanrs.exe
OutputDir={#Out}
OutputBaseFilename=TaskManRs-Setup
SetupIconFile={#Out}\app.ico
WizardSmallImageFile={#Out}\app.png
WizardSmallImageFileDynamicDark={#Out}\app.png
WizardImageFile=
WizardImageFileDynamicDark=
WizardStyle=modern dynamic windows11
Compression=lzma2/max
SolidCompression=yes
MinVersion=10.0.22000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
; "Replace Task Manager" in the app uses this folder too.
DefaultDirName={autopf}\TaskManRs
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
; The choice follows what Windows opens now, not what was chosen last time.
UsePreviousTasks=no
UsedUserAreasWarning=no

[Messages]
SetupAppTitle=TaskManRs Setup
SetupWindowTitle=TaskManRs Setup
WizardSelectTasks=Install TaskManRs
SelectTasksDesc=Version {#GetStringFileInfo(Exe, "ProductVersion")}
SelectTasksLabel2=
InstallingLabel=
FinishedHeadingLabel=TaskManRs is installed
FinishedLabel=
FinishedLabelNoIcons=
ClickFinish=

[Tasks]
Name: replace; Description: "Replace Task Manager"; Flags: unchecked; Check: not WasReplaced
Name: replaced; Description: "Replace Task Manager"; Check: WasReplaced

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\TaskManRs"; Filename: "{app}\taskmanrs.exe"

[Run]
Filename: "{app}\taskmanrs.exe"; Description: "Open TaskManRs"; Flags: postinstall nowait skipifsilent

[UninstallDelete]
; Left by the app itself: the way back, and copies it replaced while they ran.
Type: files; Name: "{app}\Restore Task Manager.reg"
Type: files; Name: "{app}\taskmanrs.exe.*"
Type: filesandordirs; Name: "{localappdata}\taskmanrs"

[Code]
const
  Redirect = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe';
  // The app's own entry in Installed apps, from "Replace" without this installer.
  OwnEntry = 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\TaskManRs';
  Blocked = 225;
  // How long "--install" takes to check that everything works.
  CheckMs = 41000;

var
  Replaced: Boolean;
  Started: DWORD;

function SetTimer(Wnd: HWND; Id, Ms: UINT; Proc: LongInt): UINT;
  external 'SetTimer@user32.dll stdcall';
function KillTimer(Wnd: HWND; Id: UINT): BOOL;
  external 'KillTimer@user32.dll stdcall';
function GetTickCount: DWORD;
  external 'GetTickCount@kernel32.dll stdcall';

function IsReplaced: Boolean;
var
  V: String;
begin
  Result := RegQueryStringValue(HKLM64, Redirect, 'Debugger', V)
    and SameText(V, '"' + ExpandConstant('{autopf}\TaskManRs\taskmanrs.exe') + '"');
end;

function WasReplaced: Boolean;
begin
  Result := Replaced;
end;

// Same as "taskmanrs --restore", but works when an antivirus has removed the app.
procedure RestoreTaskManager;
var
  Other: String;
begin
  if not IsReplaced then
    exit;
  if RegQueryStringValue(HKLM64, Redirect, 'TaskManRsPrevious', Other) then begin
    RegWriteStringValue(HKLM64, Redirect, 'Debugger', Other);
    RegDeleteValue(HKLM64, Redirect, 'TaskManRsPrevious');
  end else
    RegDeleteValue(HKLM64, Redirect, 'Debugger');
  RegDeleteKeyIfEmpty(HKLM64, Redirect);
end;

procedure CloseApp;
var
  I: Integer;
  W: HWND;
begin
  W := FindWindowByClassName('TaskManRsWindow');
  if W = 0 then
    exit;
  PostMessage(W, 16 { WM_CLOSE }, 0, 0);
  for I := 1 to 100 do begin
    if FindWindowByClassName('TaskManRsWindow') = 0 then
      break;
    Sleep(50);
  end;
  // The window is gone a moment before the process is.
  Sleep(300);
end;

function InitializeSetup: Boolean;
begin
  Replaced := IsReplaced;
  Result := True;
end;

procedure InitializeWizard;
begin
  WizardForm.WizardSmallBitmapImage.Left := WizardForm.WizardSmallBitmapImage.Left - ScaleX(12);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseApp;
  Result := '';
end;

procedure CurPageChanged(Page: Integer);
begin
  // The only question; there is nothing after it to go on to.
  if Page = wpSelectTasks then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;

procedure Tick(Wnd: HWND; Msg, Id: UINT; Time: DWORD);
var
  At: Integer;
begin
  At := GetTickCount - Started;
  if At > CheckMs then
    At := CheckMs;
  WizardForm.ProgressGauge.Position := At;
end;

procedure ReplaceTaskManager;
var
  Code: Integer;
  Timer: UINT;
begin
  WizardForm.StatusLabel.Caption := 'Replacing Task Manager...';
  WizardForm.FilenameLabel.Caption := '';
  WizardForm.ProgressGauge.Position := 0;
  WizardForm.ProgressGauge.Max := CheckMs;
  Started := GetTickCount;
  Timer := SetTimer(0, 0, 30, CreateCallback(@Tick));
  if not Exec(ExpandConstant('{app}\taskmanrs.exe'), '--install --elevated', '', SW_HIDE, ewWaitUntilTerminated, Code) then
    // Windows could not start it at all.
    RestoreTaskManager;
  KillTimer(0, Timer);
  if IsReplaced then
    exit;
  if (Code = Blocked) or (Code = 2) or (Code = 5) then
    SuppressibleMsgBox('Your antivirus blocked this app. Task Manager was not replaced.', mbError, MB_OK, IDOK)
  else
    SuppressibleMsgBox('Task Manager was not replaced. Error ' + IntToStr(Code) + '.', mbError, MB_OK, IDOK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  case CurStep of
    // Windows must not point at the app until the new one has been checked.
    ssInstall: RestoreTaskManager;
    ssPostInstall: begin
      RegDeleteKeyIncludingSubkeys(HKLM64, OwnEntry);
      if WizardIsTaskSelected('replace') or WizardIsTaskSelected('replaced') then
        ReplaceTaskManager;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then begin
    RestoreTaskManager;
    CloseApp;
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\taskmanrs');
  end;
end;
