# The sandbox

In case somebody takes a game process over through a hole in Roblox. Code: `shared/guard`.

- Each game process (Android and Mac) runs in a Windows AppContainer. It can use the internet, its own account's folder and read what it needs to play. Not the rest of the person's files, browser data or startup folder.
- Before it plays, it gives up starting programs. WebView2 is started first, so web pages still open.
- The program outside (`Tonic.exe`, `TonicMac.exe`) opens web links, downloads effect packs, keeps Discord's line for it, and holds the pointer while the camera has the mouse (Windows lets nothing in the box move or pin it).
- Other programs can still inject into the game and read or write its memory. An injected DLL has the same limits as the game. It loads from `%LOCALAPPDATA%\Tonic\hooks`, a folder listed in `hooks\folders.txt`, or anywhere every app may read (such as Program Files).
- It does **not** protect the sign-in of the account being played: the game holds it in memory.
- The Sandbox switch on the launcher's Launcher page turns it off for both clients, from the next Play. So does `TONIC_SANDBOX=0`, set before Tonic starts.

## Testing on Windows

MEASURED on Windows 11: both checks below pass on both clients, and Fizz works (tried by hand). UNVERIFIED: the rest of the by-hand list further down. Redirect output to a file: the sandboxed process writes to it.

1. `dist\android\TonicAndroid.exe --sandbox-check > check-android.log 2>&1`
2. `dist\mac\TonicMac.exe --check` (log in `%LOCALAPPDATA%\Tonic\mac\logs\last-run.log`; needs the Mac client downloaded)

Every `sandbox check:` line must say `blocked` or `not there` for Edge, Chrome, Documents and the startup folder, `yes` for the saved sign-in, `ready` for web pages, and `blocked` for starting a program after the lock (`possible` before it).

Then by hand, both clients: sign in still there, join a game, sound, controller, a web page inside Roblox, Fizz menu and "Get effects", Discord line, two accounts at once, screen capture (OBS window and game capture), any overlay, and a DLL injected from the hooks folder.
