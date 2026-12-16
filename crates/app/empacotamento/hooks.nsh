; Porte de src-tauri/windows/hooks.nsh: menus de contexto por usuário. Com PRODUCTNAME "Orquestrador" e
; MAINBINARYNAME "orquestrador", as chaves são as do Tauri; outro nome (teste) não toca nelas.
;
; Não há registro por extensão: um app novo no OpenWithProgids de uma extensão sem escolha do usuário faz o
; Windows 11 trocar o duplo clique pelo seletor "Selecione um aplicativo" (o app marcado "Novo"), e scripts
; (.bat, .cmd, .ps1, .js, .py, .sh) deixam de rodar. Para arquivos, só o "Abrir com" do clique direito.
; A lista de extensões abaixo existe só para limpar o que instalações antigas gravaram. Nunca gravar o valor
; padrão de Software\Classes\.<ext> nem mexer em ...\Explorer\FileExts\<ext>\UserChoice.

; Aplica ACAO a cada extensão que as versões antigas registravam.
!macro ORQ_OLD_EXTENSIONS ACAO
  !insertmacro ${ACAO} txt
  !insertmacro ${ACAO} md
  !insertmacro ${ACAO} json
  !insertmacro ${ACAO} jsonc
  !insertmacro ${ACAO} yaml
  !insertmacro ${ACAO} yml
  !insertmacro ${ACAO} toml
  !insertmacro ${ACAO} ini
  !insertmacro ${ACAO} cfg
  !insertmacro ${ACAO} conf
  !insertmacro ${ACAO} env
  !insertmacro ${ACAO} xml
  !insertmacro ${ACAO} csv
  !insertmacro ${ACAO} log
  !insertmacro ${ACAO} js
  !insertmacro ${ACAO} jsx
  !insertmacro ${ACAO} mjs
  !insertmacro ${ACAO} cjs
  !insertmacro ${ACAO} ts
  !insertmacro ${ACAO} tsx
  !insertmacro ${ACAO} css
  !insertmacro ${ACAO} scss
  !insertmacro ${ACAO} less
  !insertmacro ${ACAO} html
  !insertmacro ${ACAO} htm
  !insertmacro ${ACAO} vue
  !insertmacro ${ACAO} py
  !insertmacro ${ACAO} rs
  !insertmacro ${ACAO} go
  !insertmacro ${ACAO} java
  !insertmacro ${ACAO} kt
  !insertmacro ${ACAO} c
  !insertmacro ${ACAO} h
  !insertmacro ${ACAO} cpp
  !insertmacro ${ACAO} hpp
  !insertmacro ${ACAO} cs
  !insertmacro ${ACAO} rb
  !insertmacro ${ACAO} php
  !insertmacro ${ACAO} sh
  !insertmacro ${ACAO} ps1
  !insertmacro ${ACAO} bat
  !insertmacro ${ACAO} cmd
  !insertmacro ${ACAO} sql
  !insertmacro ${ACAO} gitignore
  !insertmacro ${ACAO} editorconfig
  !insertmacro ${ACAO} properties
  !insertmacro ${ACAO} lock
  !insertmacro ${ACAO} dockerfile
  !insertmacro ${ACAO} makefile
  !insertmacro ${ACAO} swift
  !insertmacro ${ACAO} dart
  !insertmacro ${ACAO} scala
!macroend

; Só o nosso valor: a chave .<ext> e a OpenWithProgids também guardam o que é de outros apps.
!macro ORQ_REMOVE_EXTENSION EXT
  DeleteRegValue HKCU "Software\Classes\.${EXT}\OpenWithProgids" "${PRODUCTNAME}.File"
!macroend

!macro ORQ_REMOVE_OLD_REGISTRATION
  !insertmacro ORQ_OLD_EXTENSIONS ORQ_REMOVE_EXTENSION
  DeleteRegKey HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\SupportedTypes"
  DeleteRegKey HKCU "Software\Classes\${PRODUCTNAME}.File"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe" "FriendlyAppName" "${PRODUCTNAME}"
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\DefaultIcon" "" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'

  WriteRegStr HKCU "Software\Classes\*\shell\${PRODUCTNAME}" "" "Abrir com ${PRODUCTNAME}"
  WriteRegStr HKCU "Software\Classes\*\shell\${PRODUCTNAME}" "Icon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\*\shell\${PRODUCTNAME}\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'

  WriteRegStr HKCU "Software\Classes\Directory\shell\${PRODUCTNAME}" "" "Abrir pasta no ${PRODUCTNAME}"
  WriteRegStr HKCU "Software\Classes\Directory\shell\${PRODUCTNAME}" "Icon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\Directory\shell\${PRODUCTNAME}\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\${PRODUCTNAME}" "" "Abrir pasta no ${PRODUCTNAME}"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\${PRODUCTNAME}" "Icon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\${PRODUCTNAME}\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%V"'

  ; Roda também na atualização (`/S /UPDATE /R` do updater): tira o que as versões antigas gravaram.
  !insertmacro ORQ_REMOVE_OLD_REGISTRATION
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro ORQ_REMOVE_OLD_REGISTRATION
  DeleteRegKey HKCU "Software\Classes\*\shell\${PRODUCTNAME}"
  DeleteRegKey HKCU "Software\Classes\Directory\shell\${PRODUCTNAME}"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\${PRODUCTNAME}"
  DeleteRegKey HKCU "Software\Classes\Applications\${MAINBINARYNAME}.exe"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend
