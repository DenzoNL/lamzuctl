lamzuctl {{VERSION}} - portable (Windows x64)
==========================================

An unofficial configurator for Lamzu mice. Not affiliated with Lamzu.

  lamzud.exe      background agent: owns the mouse, shows the tray icon
  lamzu-app.exe   the app (starts lamzud.exe from this folder if it isn't running)
  lamzuctl.exe    command-line tool ("lamzuctl --help")

Run lamzud.exe for the tray icon, or lamzu-app.exe to open the app. Keep the
three files together in one folder. Right-click the tray icon to switch
profile or DPI, turn on "Start at login", or quit; double-click it to open the
app. "lamzuctl agent stop" stops the agent from a terminal.

The Stream Deck plugin is a separate download (lamzuctl-streamdeck-*.streamDeckPlugin
on the releases page). It looks for lamzud.exe in %LOCALAPPDATA%\Programs\lamzuctl
(where the installer puts it), on PATH, or in the folder set in a key's settings.

Logs: %LOCALAPPDATA%\lamzuctl\logs\lamzud.log

Windows SmartScreen may warn because the files are not code-signed.

https://github.com/DenzoNL/lamzuctl - MIT License (LICENSE.txt)
