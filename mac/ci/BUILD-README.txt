Tonic for macOS - test build

Unzip the whole folder somewhere simple, such as C:\TonicMac, and double-click
TonicMac.exe.

Double-click Settings.cmd for the settings panel: frame rate limit, VSync,
window size, FFlags, sign out and a detailed log.

If you installed Fizz, Tonic's depth shader add-on, the settings panel has a "Depth
shaders" switch (off by default). The add-on's menu key (Insert unless you
changed it) opens the shader menu. It needs the Metal renderer.

It downloads Roblox's Mac client into %LOCALAPPDATA%\Tonic\mac, then runs it.
Roblox's window opens on the sign-in screen, and you stay signed in. Sound works on
Windows 11.

It draws with Metal on Vulkan where the graphics card has Vulkan 1.3, and with
OpenGL otherwise; Settings has a Renderer choice. Metal needs Microsoft's
Visual C++ 2015-2022 x64 runtime, which most PCs already have. The log says
which one is used and, every five seconds, the frame rate.

Windows may warn that this is an unknown program, because it is not signed
(choose "More info", then "Run anyway").

Use a spare Roblox account. Roblox could flag an unofficial setup.

If it stops or misbehaves, the whole run is in %LOCALAPPDATA%\Tonic\mac\logs\last-run.log
(last-run-2.log for account 2). Each account signs in once and is kept in
%LOCALAPPDATA%\Tonic\accounts. A second copy takes the next account. For a
fuller log, run TonicMac.exe --debug.

Source: https://github.com/Gameknight908/Tonic (GPL-3.0-or-later), mac folder, based
on CoderDayton/nightcap-mac. sysroot\usr\lib holds LLVM's libc++ (Apache-2.0
with LLVM exceptions).
