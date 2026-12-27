; makensis /DVERSION=x.y.z /DAPP=<trove-rig.exe> /DCLI=<trove-rig-cli.exe> /DNOTICES=<file> /DOUT=<setup.exe> packaging\setup.nsi

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh

Name "Trove-RIG"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Trove-RIG"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Trove-RIG"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Trove-RIG setup"
VIAddVersionKey "LegalCopyright" "AGPL-3.0-or-later"

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Trove-RIG"
!define MUI_ICON "..\editor\icons\icon.ico"
!define MUI_UNICON "..\editor\icons\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\trove-rig.exe"

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Trove-RIG"
  SectionIn RO
  SetOutPath "$INSTDIR"
  ClearErrors
  File "/oname=trove-rig.exe" "${APP}"
  File "/oname=trove-rig-cli.exe" "${CLI}"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "Close Trove-RIG and run this setup again." /SD IDOK
    Abort
  ${EndIf}
  File "/oname=LICENSE.txt" "..\LICENSE"
  File "/oname=THIRD_PARTY_NOTICES.txt" "${NOTICES}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Trove-RIG.lnk" "$INSTDIR\trove-rig.exe"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Trove-RIG"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" '"$INSTDIR\trove-rig.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Open .gr2 files with Trove-RIG" Files
  WriteRegStr HKCU "Software\Classes\Trove-RIG.gr2" "" "Granny 3D file"
  WriteRegStr HKCU "Software\Classes\Trove-RIG.gr2\DefaultIcon" "" "$INSTDIR\trove-rig.exe,0"
  WriteRegStr HKCU "Software\Classes\Trove-RIG.gr2\shell\open\command" "" '"$INSTDIR\trove-rig.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\.gr2\OpenWithProgids" "Trove-RIG.gr2" ""
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Section "Desktop shortcut"
  CreateShortcut "$DESKTOP\Trove-RIG.lnk" "$INSTDIR\trove-rig.exe"
SectionEnd

Section "Uninstall"
  ClearErrors
  Delete "$INSTDIR\trove-rig.exe"
  Delete "$INSTDIR\trove-rig-cli.exe"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "Close Trove-RIG and try again." /SD IDOK
    Abort
  ${EndIf}
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Trove-RIG.lnk"
  Delete "$DESKTOP\Trove-RIG.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "Software\Classes\Trove-RIG.gr2"
  DeleteRegValue HKCU "Software\Classes\.gr2\OpenWithProgids" "Trove-RIG.gr2"
SectionEnd
