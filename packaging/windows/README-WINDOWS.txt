Khetm for Windows (x64)
=======================

RUN
1. Unzip this folder anywhere (e.g. C:\Khetm). Keep the files together.
2. Double-click start.bat.
   - Windows SmartScreen may warn because the exe is not code-signed:
     click "More info" then "Run anyway".
   - Windows Firewall may ask; Khetm only listens on 127.0.0.1
     (this computer), so you can safely allow or cancel.
3. Your browser opens http://127.0.0.1:3000 after a few seconds.
   If it does not, open that address manually.
4. Register your account on the sign-up page. That is your login.
   Note: the first account is a regular user; there is no separate
   admin bootstrap yet.

STOP
Close the black console window, or press Ctrl+C in it.

YOUR DATA
Everything lives in the "data" folder next to khetm.exe:
database, uploaded files, and secret.txt (keep it private; it signs
your sessions). To back up Khetm, stop it and copy the data folder.
To move Khetm, move the whole folder including data.

SETTINGS
Edit start.bat to change the port (OPEN_DRIVE_PORT). If you change
the port, also change OPEN_DRIVE_PUBLIC_URL to match.

TROUBLESHOOTING
- "Port already in use": another program uses 3000; change the port
  in start.bat as above.
- Page does not load: check the console window for errors and make
  sure the frontend folder sits next to khetm.exe.
