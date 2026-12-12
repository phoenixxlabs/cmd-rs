Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include Sections.nsh
!include FileFunc.nsh
!include WinMessages.nsh

!define APP "Software\PhoenixxLabs\cmd-rs"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.cmd-rs"
!define FRAGMENT "$LOCALAPPDATA\Microsoft\Windows Terminal\Fragments\PhoenixxLabs.cmd-rs"
!define MENU "$SMPROGRAMS\cmd-rs"
Name "cmd-rs"
Caption "cmd-rs ${VERSION} Setup"
OutFile "..\dist\cmd-rs-engine.exe"
InstallDir "$LOCALAPPDATA\Programs\cmd-rs"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "cmd-rs"
VIAddVersionKey "CompanyName" "PhoenixxLabs"
VIAddVersionKey "FileDescription" "cmd-rs Setup"
VIAddVersionKey "LegalCopyright" "Copyright 2026 Phoenixx"
VIAddVersionKey "FileVersion" "${VERSION}"
ManifestDPIAware true
ShowInstDetails nevershow
Var WtPath
SilentInstall silent
!define MUI_ICON "..\docs\images\phoenixxlabs.ico"
!define MUI_UNICON "..\docs\images\phoenixxlabs.ico"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
Section "cmd-rs and Start menu launcher" Core
  SectionIn RO
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  ClearErrors
  GetTempFileName $0 "$INSTDIR"
  IfErrors Failed
  ${If} ${RunningX64}
    File /oname=$0 "..\dist\cmd-rs-x64.exe"
  ${Else}
    File /oname=$0 "..\dist\cmd-rs-x86.exe"
  ${EndIf}
  IfErrors Failed
  IfFileExists "$INSTDIR\cmd-rs.exe" 0 Fresh
  System::Call 'kernel32::ReplaceFileW(w "$INSTDIR\cmd-rs.exe", w r0, p 0, i 0, p 0, p 0)i.r1'
  StrCmp $1 0 Failed Installed
  Fresh:
  Rename "$0" "$INSTDIR\cmd-rs.exe"
  IfErrors Failed Installed
  Failed:
  Delete "$0"
  Abort "Could not install cmd-rs. Close running copies and try again."
  Installed:
  File /oname=cmd-rs.ico "..\docs\images\phoenixxlabs.ico"
  File "..\LICENSE"
  File "..\COMMERCIAL-LICENSE.md"
  File /oname=Getting_started.txt "getting-started.txt"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateDirectory "${MENU}"
  SetOutPath "$PROFILE"
  CreateShortcut "${MENU}\cmd-rs.lnk" "$INSTDIR\cmd-rs.exe" "" "$INSTDIR\cmd-rs.ico"
  CreateShortcut "${MENU}\Getting started.lnk" "$INSTDIR\Getting_started.txt"
  WriteRegStr HKCU "${ARP}" "DisplayName" "cmd-rs"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\cmd-rs.ico"
  WriteRegStr HKCU "${ARP}" "Publisher" "PhoenixxLabs"
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${ARP}" "URLInfoAbout" "https://phoenixxlabs.com/cmd"
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
SectionEnd

Section /o "Desktop shortcut" Desktop
  CreateShortcut "$DESKTOP\cmd-rs.lnk" "$INSTDIR\cmd-rs.exe" "" "$INSTDIR\cmd-rs.ico"
SectionEnd
Section "CMD mode shortcut" Compat
  CreateShortcut "${MENU}\cmd-rs (CMD mode).lnk" "$INSTDIR\cmd-rs.exe" "/session:redirect" "$INSTDIR\cmd-rs.ico"
SectionEnd
Section /o "Windows Terminal profile" Terminal
  CreateDirectory "${FRAGMENT}"
  SetOutPath "${FRAGMENT}"
  File /oname=cmd-rs.json "terminal-profile.json"
  SetOutPath "$PROFILE"
SectionEnd
Section /o "Launch in wt-rs" Wt
  CreateShortcut "${MENU}\cmd-rs in wt-rs.lnk" "$WtPath" '-p "cmd-rs" -d "$PROFILE"'
  WriteRegStr HKCU "${APP}" "WtPath" "$WtPath"
SectionEnd
Section /o "Use cmd-rs as my account's ComSpec" DefaultCmd
  ReadRegStr $0 HKCU "Environment" "ComSpec"
  ${If} $0 == ""
    WriteRegStr HKCU "Environment" "ComSpec" "$INSTDIR\cmd-rs.exe"
    WriteRegDWORD HKCU "${APP}" "OwnsComSpec" 1
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=2000
  ${EndIf}
SectionEnd

!macro RestoreDefault
  ReadRegDWORD $1 HKCU "${APP}" "OwnsComSpec"
  ReadRegStr $0 HKCU "Environment" "ComSpec"
  ${If} $0 == "$INSTDIR\cmd-rs.exe"
  ${AndIf} $1 == 1
    DeleteRegValue HKCU "Environment" "ComSpec"
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=2000
  ${EndIf}
  DeleteRegValue HKCU "${APP}" "OwnsComSpec"
!macroend

!macro Remember INDEX VALUE FILE
  ${If} ${SectionIsSelected} ${${INDEX}}
    WriteRegDWORD HKCU "${APP}" "${VALUE}" 1
  ${Else}
    ReadRegDWORD $1 HKCU "${APP}" "${VALUE}"
    ${If} $1 == 1
      Delete "${FILE}"
    ${EndIf}
    WriteRegDWORD HKCU "${APP}" "${VALUE}" 0
  ${EndIf}
!macroend

Section -Finish
  !insertmacro Remember Desktop Desktop "$DESKTOP\cmd-rs.lnk"
  !insertmacro Remember Compat Compat "${MENU}\cmd-rs (CMD mode).lnk"
  !insertmacro Remember Terminal Terminal "${FRAGMENT}\cmd-rs.json"
  !insertmacro Remember Wt Wt "${MENU}\cmd-rs in wt-rs.lnk"
  ${IfNot} ${SectionIsSelected} ${DefaultCmd}
    !insertmacro RestoreDefault
  ${EndIf}
SectionEnd

!macro Option INDEX FLAG
  IntOp $1 $0 & ${FLAG}
  ${If} $1 != 0
    !insertmacro SelectSection ${${INDEX}}
  ${Else}
    !insertmacro UnselectSection ${${INDEX}}
  ${EndIf}
!macroend

Function .onInit
  SetShellVarContext current
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\cmd-rs"
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/Options=" $0
  IfErrors 0 +2
  Abort
  !insertmacro Option Desktop 1
  !insertmacro Option Compat 2
  !insertmacro Option Terminal 4
  !insertmacro Option Wt 8
  !insertmacro Option DefaultCmd 16
  ${If} ${SectionIsSelected} ${Wt}
    ReadEnvStr $WtPath "CMDRS_SETUP_TERMINAL"
    IfFileExists "$WtPath" +2
    Abort
  ${EndIf}
  ${If} ${SectionIsSelected} ${DefaultCmd}
    ReadRegStr $0 HKCU "Environment" "ComSpec"
    ${If} $0 != ""
    ${AndIf} $0 != "$INSTDIR\cmd-rs.exe"
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd
!macro RemoveOwned VALUE FILE
  ReadRegDWORD $1 HKCU "${APP}" "${VALUE}"
  ${If} $1 == 1
    Delete "${FILE}"
  ${EndIf}
!macroend

Section "Uninstall"
  SetShellVarContext current
  StrCmp $INSTDIR "$LOCALAPPDATA\Programs\cmd-rs" +2
  Abort "Run the uninstaller from the installed cmd-rs folder."
  !insertmacro RestoreDefault
  ClearErrors
  Delete "$INSTDIR\cmd-rs.exe"
  IfErrors 0 +2
  Abort "Close cmd-rs windows and run Uninstall again."
  !insertmacro RemoveOwned Desktop "$DESKTOP\cmd-rs.lnk"
  !insertmacro RemoveOwned Compat "${MENU}\cmd-rs (CMD mode).lnk"
  !insertmacro RemoveOwned Terminal "${FRAGMENT}\cmd-rs.json"
  !insertmacro RemoveOwned Wt "${MENU}\cmd-rs in wt-rs.lnk"
  Delete "${MENU}\Getting started.lnk"
  Delete "${MENU}\cmd-rs.lnk"
  RMDir "${MENU}"
  RMDir "${FRAGMENT}"
  Delete "$INSTDIR\Getting_started.txt"
  Delete "$INSTDIR\cmd-rs.ico"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\COMMERCIAL-LICENSE.md"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${ARP}"
  DeleteRegKey HKCU "${APP}"
SectionEnd
