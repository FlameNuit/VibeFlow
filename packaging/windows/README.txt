VibeFlow - visual builder of AI agents and workflows

vibeflow-desktop.exe   Desktop application (window + icon in the notification area).
vibeflow.exe           Web server: "vibeflow.exe start --open", then http://127.0.0.1:3011

Data
  Desktop application: %APPDATA%\VibeFlow
  Portable version:    the "data" folder beside the programs
  Web server:          %USERPROFILE%\.vibeflow, or the folder given by --data-dir

The database and the encryption key of the credentials are in this folder: save both together.

Agents can run commands and change files with the rights of your Windows account.
Read docs/DEPLOIEMENT_WEB.md in the sources before you open the server to a network.

License: Apache-2.0 (LICENSE). Third-party content: NOTICE.
