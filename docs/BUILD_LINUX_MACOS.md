# Construire VibeFlow sous Linux et macOS

> **Ces procédures n'ont jamais été exécutées.** Le projet a été développé et testé sous Windows 11 uniquement. Elles suivent la
> documentation de Rust, de trunk et de Tauri 2. Consignez ici le résultat du premier essai (TD-PKG-02).

## Linux (Ubuntu 22.04 ou plus récent)

```bash
sudo apt install build-essential pkg-config curl file libssl-dev \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libdbus-1-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup target add wasm32-unknown-unknown
cargo install trunk tauri-cli --locked

(cd crates/frontend/vibeflow-ui && trunk build --release)
cargo build --release -p vibeflow-server          # target/release/vibeflow
(cd crates/apps/vibeflow-desktop && cargo tauri build --bundles deb,appimage)
```

Les paquets sont attendus dans `target/release/bundle/deb` et `target/release/bundle/appimage`. Construisez sur la plus ancienne
distribution visée : la version de glibc de la machine de construction devient le minimum requis.

```bash
sudo apt install ./VibeFlow_<version>_amd64.deb
chmod +x VibeFlow_<version>_amd64.AppImage && ./VibeFlow_<version>_amd64.AppImage
```

Données : `~/.local/share/vibeflow`.

## macOS 12 ou plus récent

```bash
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup target add wasm32-unknown-unknown x86_64-apple-darwin aarch64-apple-darwin
cargo install trunk tauri-cli --locked

(cd crates/frontend/vibeflow-ui && trunk build --release)
(cd crates/apps/vibeflow-desktop && cargo tauri build --target universal-apple-darwin --bundles dmg)
```

Le `.dmg` est attendu dans `target/universal-apple-darwin/release/bundle/dmg`. Données :
`~/Library/Application Support/VibeFlow`.

Pour une distribution publique, la signature et la notarisation utilisent `APPLE_SIGNING_IDENTITY`, `APPLE_ID`,
`APPLE_PASSWORD` (mot de passe d'application) et `APPLE_TEAM_ID`. Sans elles, la première ouverture se fait par clic droit puis
« Ouvrir ».

## À vérifier au premier essai

- [ ] compilation de `rquickjs` (compilateur C requis) ;
- [ ] icône de la zone de notification (GNOME demande l'extension AppIndicator) ;
- [ ] fermeture de la fenêtre, instance unique, conservation du port et des données ;
- [ ] outil Bash natif (`/bin/bash`) ;
- [ ] ouverture des liens externes (`xdg-open`, `open`).
