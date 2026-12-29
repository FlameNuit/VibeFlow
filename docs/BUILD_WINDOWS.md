# Construire VibeFlow sous Windows

## Prérequis

| Outil | Version | Installation |
|---|---|---|
| Rust (MSVC) | 1.92 ou plus récent | <https://rustup.rs>, puis `rustup target add wasm32-unknown-unknown` |
| Visual Studio Build Tools | 2019 ou plus récent, « Développement Desktop en C++ » | <https://visualstudio.microsoft.com/downloads/> |
| trunk | 0.21 ou plus récent | `cargo install trunk --locked` |
| NSIS (installateur) | 3.x | <https://nsis.sourceforge.io> |
| WebView2 (application de bureau) | présent dans Windows 11 | |

Node.js n'est pas nécessaire.

## Commandes

```powershell
scripts\build.ps1                                  # tout : dist\windows
scripts\build.ps1 -Configuration Debug -NoPackage  # programmes de développement
scripts\build.ps1 -Test                            # tests, puis construction
scripts\build.ps1 -PackageOnly                     # refait les paquets sans recompiler
scripts\test_packages.ps1                          # contrôle réel des paquets (installe puis désinstalle)
```

| Résultat | Contenu |
|---|---|
| `target\release\vibeflow.exe` | serveur et interface, en ligne de commande |
| `target\release\vibeflow-desktop.exe` | application de bureau |
| `dist\windows\VibeFlow-<version>-windows-x64-setup.exe` | installateur pour l'utilisateur courant |
| `dist\windows\VibeFlow-<version>-windows-x64-portable.zip` | version portable (données dans `data`) |
| `dist\windows\SHA256SUMS.txt` | empreintes |

L'interface est intégrée à la compilation du serveur : après une modification de `vibeflow-ui`, relancez `build.ps1` (ou
`trunk build --release` puis `cargo build -p vibeflow-server`).

## Développement de l'interface

```powershell
cd crates\frontend\vibeflow-ui
trunk watch
```

Dans un second terminal, le serveur lit les fichiers sans être recompilé :

```powershell
$env:VIBEFLOW_UI_DIR = "dist\ui"; cargo run -p vibeflow-server -- start
```

## Icônes

`python scripts\gen_icons.py` (Pillow) régénère le logo de l'interface, le favicon et les icônes de l'application et
de l'installateur à partir de `assets\brand\vibeflow.png`. Pour changer de logo, remplacer ce fichier, relancer le
script, puis la construction.

## Signature

Les programmes ne sont pas signés (TD-PKG-01). Avec un certificat : `signtool sign /fd SHA256 /tr <serveur> /td SHA256 <fichier>`
sur les deux programmes **avant** la création de l'installateur, puis sur l'installateur.
