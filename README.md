<p align="center"><img src="docs/branding/logo-1024.png" width="160" alt="Logo Dawal PDF"></p>

<h1 align="center">Dawal PDF</h1>

<p align="center"><a href="https://github.com/mouhac/dawal-pdf/releases/latest"><b>⬇️ Télécharger Dawal PDF pour Windows</b></a></p>

<p align="center"><img src="docs/branding/identite-visuelle.png" width="720" alt="Identité visuelle de Dawal PDF"></p>

Lecteur et éditeur PDF natif pour Windows. **Cœur 100 % Rust**, interface **Flutter**,
reliés par [flutter_rust_bridge](https://github.com/fzyzcjy/flutter_rust_bridge) 2.13.

> État : v0.2. Page d'accueil (outils, fichiers récents et favoris avec miniatures), onglets
> de documents, glisser-déposer, lecteur (miniatures, zoom, navigation), fusion, division,
> thème sombre/clair, et intégration Windows (lecteur PDF par défaut).

## Architecture

```
dawal_pdf/
├── core/                 # dawal_core : toute la logique PDF, en Rust pur, testée
│   ├── src/engine/       #   interface RenderEngine + moteurs hayro (principal) et PDFium (secours)
│   ├── src/document.rs   #   PdfDocument : ouvrir, tailles de pages, rendu PNG, miniatures
│   ├── src/ops.rs        #   fusion et division (lopdf)
│   ├── src/ranges.rs     #   lecture des plages « 1-3, 5, 8- »
│   ├── src/recents.rs    #   fichiers récents / favoris (%APPDATA%\DawalPDF\recents.json)
│   ├── src/system.rs     #   intégration Windows : association .pdf, lecteur par défaut
│   ├── src/bin/dawal.rs  #   petit outil en ligne de commande pour tester sans interface
│   └── tests/            #   tests d'intégration (cargo test)
├── rust/                 # pont flutter_rust_bridge : fine couche qui expose dawal_core à Dart
│   └── src/api/          #   document.rs (lecteur), tools.rs (fusion, division), app.rs (récents, Windows)
├── rust_builder/         # cargokit : compile rust/ automatiquement pendant `flutter run`
├── lib/                  # interface Flutter
│   ├── main.dart
│   ├── app/              #   état global (onglets, thème, récents), thème, catalogue des outils
│   ├── ui/               #   shell (barre + onglets), home_page, viewer_page, merge/split, préférences
│   └── src/rust/         #   code Dart GÉNÉRÉ (ne pas modifier à la main)
└── windows/              # projet Windows (runner C++ généré par Flutter)
```

### Moteurs de rendu

Tout passe par le trait `RenderEngine` (`core/src/engine/mod.rs`) :

| Moteur | Rôle | Dépendance |
|---|---|---|
| [hayro](https://github.com/LaurenzV/hayro) | **principal**, toujours utilisé d'abord | 100 % Rust, rien à installer |
| PDFium via [pdfium-render](https://github.com/ajrcarey/pdfium-render) | **secours** si hayro n'arrive pas à ouvrir un fichier, ou sur choix de l'utilisateur | `pdfium.dll` à côté de l'exécutable (facultatif) |

Sans `pdfium.dll`, l'application fonctionne normalement avec hayro seul.
Pour activer le secours, téléchargez `pdfium-win-x64.tgz` depuis
[pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases) et copiez `bin/pdfium.dll`
à côté de `dawal_pdf.exe` (ou définissez `DAWAL_PDFIUM_DIR`). Pour compiler sans PDFium du tout :
`default-features = false` sur `dawal_core` dans `rust/Cargo.toml`.

La fusion et la division utilisent [lopdf](https://github.com/J-F-Liu/lopdf).

### Polices compatibles intégrées

Pour modifier un texte en gardant l'aspect d'origine, Dawal cherche d'abord la police du PDF
sur l'ordinateur. Si elle n'y est pas, il utilise une police libre livrée avec lui et
**métriquement compatible** (mêmes largeurs de lettres) : Carlito pour Calibri, Caladea pour
Cambria, Arimo pour Arial, Tinos pour Times New Roman, Cousine pour Courier New, et les TeX Gyre
pour Arial Narrow, Palatino, Bookman, Century Schoolbook et Century Gothic. Liste et licences
(SIL OFL 1.1, GUST) : [core/fonts/README.md](core/fonts/README.md).

## Lancer sur Windows

Prérequis : Rust (stable, ≥ 1.92 ; `rustup update` si besoin), Flutter (≥ 3.38) avec le support Windows, et
Visual Studio 2022 avec la charge « Développement Desktop en C++ » (nécessaire à Flutter Windows).

```powershell
cd dawal_pdf
flutter doctor            # vérifier que « Windows » est coché
flutter pub get
flutter run -d windows    # compile le cœur Rust puis lance l'application
```

Version optimisée : `flutter build windows --release` →
`build\windows\x64\runner\Release\dawal_pdf.exe`.

Ouvrir un fichier directement : `dawal_pdf.exe C:\chemin\document.pdf`
(c'est aussi ce qu'utilise « Ouvrir avec » de Windows).

### Faire de Dawal PDF le lecteur PDF par défaut

Préférences (icône engrenage) → **Définir par défaut**, ou le bouton de la page d'accueil.
Dawal s'enregistre dans le registre de l'utilisateur (`HKCU`, sans droits administrateur :
ProgID `DawalPDF.Document`, « Ouvrir avec », `RegisteredApplications`) puis ouvre
*Paramètres > Applications par défaut > Dawal PDF*. Depuis Windows 10, Windows exige que
l'utilisateur confirme lui-même ce choix : il suffit de cliquer sur « .pdf » puis « Dawal PDF ».
Un double-clic sur un PDF ouvre ensuite le fichier dans un onglet de Dawal.

Code : `core/src/system.rs`. Pour tout retirer : Préférences → « Retirer l'association ».

### Logo

Déposez `assets/branding/logo.png` (carré, 512 px) : il remplace l'icône provisoire partout
dans l'application. Pour l'icône de l'exécutable, remplacez `windows/runner/resources/app_icon.ico`.

### Raccourcis

| Raccourci | Action |
|---|---|
| Ctrl + O | Ouvrir un PDF (ou glisser-déposer dans la fenêtre) |
| Ctrl + W / Ctrl + Tab | Fermer / changer d'onglet |
| Ctrl + , | Préférences |
| Ctrl + / Ctrl − / Ctrl + molette | Zoom |
| Ctrl + 0 | Ajuster à la largeur |
| Ctrl + Début / Fin | Première / dernière page |

## Tester le cœur Rust seul

```powershell
cd core
cargo test                         # 14 tests : rendu, fusion, division, plages, moteurs
cargo run --release --bin dawal -- info document.pdf
cargo run --release --bin dawal -- render document.pdf 1 page1.png 2
cargo run --release --bin dawal -- merge sortie.pdf a.pdf b.pdf
cargo run --release --bin dawal -- split document.pdf "1-3,5,8-" dossier_sortie
```

## Modifier l'API Rust ↔ Dart

1. Modifiez ou ajoutez des fonctions publiques dans `rust/src/api/`.
2. Régénérez les liaisons :
   ```powershell
   cargo install flutter_rust_bridge_codegen --version 2.13.0
   flutter_rust_bridge_codegen generate
   ```
3. Utilisez les nouvelles fonctions depuis `lib/src/rust/api/*.dart`.

## Limites connues (prochaines étapes)

- Fusion : les signets, formulaires (AcroForm) et balises d'accessibilité des sources ne sont pas encore repris.
- Division : les signets sont retirés des fichiers produits.
- PDF protégés par mot de passe : message d'erreur clair, mais pas encore de saisie du mot de passe.
- Pas encore de sélection/recherche de texte, d'annotations ni d'édition de contenu.


## Installateur Windows

```powershell
winget install JRSoftware.InnoSetup   # une seule fois
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

Produit `dist\DawalPDF-Setup-<version>.exe` : assistant en français, installation sans droits
administrateur dans `%LOCALAPPDATA%\Programs\Dawal PDF`, raccourcis menu Démarrer et Bureau,
« Ouvrir avec » pour les .pdf, désinstallation depuis Paramètres > Applications.

## Version Linux Ubuntu (.deb)

Chaque publication sur GitHub (ou déclenchement manuel dans **Actions → Releases Windows & Ubuntu Linux**)
compile automatiquement le paquet Ubuntu `dawal-pdf_<version>_amd64.deb`.

### Installer sur Ubuntu
```bash
sudo apt install ./dawal-pdf_*_amd64.deb
```

Le paquet installe Dawal PDF dans `/opt/dawal-pdf`, ajoute la commande `dawal-pdf`, l'icône dans
le lanceur d'applications et l'association `.pdf`. Dans **Préférences → Définir par défaut**,
Dawal configure automatiquement `xdg-mime` pour devenir le lecteur PDF par défaut.

### Compiler soi-même sur Ubuntu
```bash
sudo apt install clang cmake ninja-build pkg-config libgtk-3-dev liblzma-dev dpkg-dev
flutter config --enable-linux-desktop
flutter pub get
bash installer/build-deb.sh
```
