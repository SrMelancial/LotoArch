LotoArch for Windows 10 (1803 or newer) and Windows 11, 64-bit
===============================================================

1. Extract this folder to a permanent place, for example C:\LotoArch.
2. Plug the OSC482F into USB.
3. Double-click lotoarch.exe to open the window.

If Windows SmartScreen warns about an "unknown publisher": More info > Run anyway.
The program is not digitally signed.

Driver (WinUSB)
---------------
LotoArch uses the WinUSB driver, the same as LOTO's official program. If the official program already
works on this computer, there is nothing to do. If LotoArch says it cannot find the device or that
Windows gave no access:
  - download Zadig from https://zadig.akeo.ie
  - Options > List All Devices, pick the device with USB ID 8102 8102
  - choose WinUSB and click Install Driver (or Replace Driver)
Close LOTO's official program first: the device accepts only one program at a time.

Command line (PowerShell, in this folder)
-----------------------------------------
  .\lotoarch.exe ajuda                 (help; tool names are Portuguese words)
  .\lotoarch.exe auto
  .\lotoarch.exe idioma lingua=pt      (textos em portugues)
  .\lotoarch.exe --simular             (try it without a device)

Claude Code (MCP)
-----------------
  claude mcp add --scope user lotoarch -- C:\LotoArch\lotoarch.exe mcp

Before updating, stop the background service:
  .\lotoarch.exe encerrar
