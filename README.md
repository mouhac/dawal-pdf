# Dawal PDF

Lecteur et éditeur PDF natif pour Windows. **Cœur 100 % Rust**, interface **Flutter**,
reliés par [flutter_rust_bridge](https://github.com/fzyzcjy/flutter_rust_bridge) 2.13.

> État : squelette v0.1. Il sait ouvrir un PDF, afficher ses pages (miniatures, zoom,
> navigation), fusionner plusieurs PDF et diviser un PDF.

## Architecture

```
dawal_pdf/
├── core/                 # dawal_core : toute la logique PDF, en Rust pur, testée
│   ├── src/engine/       #   interface RenderEngine + moteurs hayro (principal) et PDFium (secours)
│   ├── src/document.rs   #   PdfDocument : ouvrir, tailles de pages, rendu PNG, miniatures
│   ├── src/ops.rs        #   fusion et division (lopdf)
│   ├── src/ranges.rs     #   lecture des plages « 1-3, 5, 8- »
│   ├── src/bin/dawal.rs  #   petit outil en ligne de commande pour tester sans interface
│   └── tests/            #   tests d'intégration (cargo test)
├── rust/                 # pont flutter_rust_bridge : fine couche qui expose dawal_core à Dart
│   └── src/api/          #   document.rs (lecteur) et tools.rs (fusion, division)
├── rust_builder/         # cargokit : compile rust/ automatiquement pendant `flutter run`
├── lib/                  # interface Flutter
│   ├── main.dart
│   ├── ui/               #   home_shell, viewer_page, merge_page, split_page, page_cache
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

### Raccourcis

| Raccourci | Action |
|---|---|
| Ctrl + O | Ouvrir un PDF |
| Ctrl + / Ctrl − / Ctrl + molette | Zoom |
| Ctrl + 0 | Ajuster à la largeur |
| Ctrl + Début / Fin | Première / dernière page |

## Tester le cœur Rust seul

```powershell
cd core
cargo test                         # 12 tests : rendu, fusion, division, plages, moteurs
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
