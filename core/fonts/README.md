# Polices intégrées à Dawal PDF

Quand un PDF utilise une police qui n'est pas installée sur l'ordinateur (Calibri,
Cambria, Arial Narrow…), Dawal écrit le texte de remplacement avec une police libre
**métriquement compatible** : chaque lettre a exactement la même largeur que dans la
police d'origine, donc la ligne garde sa longueur et sa mise en page.

Ordre de recherche (voir `core/src/fonts.rs`) :

1. la police d'origine installée sur l'ordinateur ;
2. sa police compatible ci-dessous ;
3. la police compatible de la même catégorie (sans empattement → Arimo,
   avec empattement → Tinos, chasse fixe → Cousine) ;
4. en dernier recours, une police standard PDF (Helvetica, Times, Courier).

Les polices sont compilées dans le cœur Rust (fonctionnalité Cargo `bundled-fonts`,
activée par défaut). `DAWAL_BUNDLED_FONTS=0` les désactive.

| Police intégrée | Remplace (mêmes largeurs) | Licence | Auteurs |
|---|---|---|---|
| Arimo | Arial, Helvetica, Liberation Sans, Nimbus Sans | SIL OFL 1.1 | Google (Steve Matteson) |
| Tinos | Times New Roman, Times, Liberation Serif, Nimbus Roman | SIL OFL 1.1 | Google (Steve Matteson) |
| Cousine | Courier New, Courier, Liberation Mono, Nimbus Mono | SIL OFL 1.1 | Google (Steve Matteson) |
| Carlito | Calibri | SIL OFL 1.1 | tyPoland, Łukasz Dziedzic |
| Caladea | Cambria | SIL OFL 1.1 | Carolina Giovagnoli, Andrés Torresi (Huerta Tipográfica) |
| TeX Gyre Heros Cn | Arial Narrow, Helvetica Narrow | GUST Font License | B. Jackowski, J. M. Nowacki |
| TeX Gyre Pagella | Palatino Linotype, Palatino, Book Antiqua | GUST Font License | B. Jackowski, J. M. Nowacki |
| TeX Gyre Bonum | Bookman Old Style, ITC Bookman | GUST Font License | B. Jackowski, J. M. Nowacki |
| TeX Gyre Schola | Century Schoolbook | GUST Font License | B. Jackowski, J. M. Nowacki |
| TeX Gyre Adventor | Century Gothic, ITC Avant Garde Gothic | GUST Font License | B. Jackowski, J. M. Nowacki |

Chaque famille est fournie en 4 styles (normal, gras, italique, gras italique) :
40 fichiers, environ 11,7 Mo.

## Licences

- `licences/OFL-1.1.txt` : SIL Open Font License 1.1 (Arimo, Tinos, Cousine, Carlito,
  Caladea). Copyright 2010-2020 Google LLC ; 2010-2013 tyPoland Lukasz Dziedzic
  (Reserved Font Name « Carlito ») ; 2012 The Caladea Project Authors.
- `licences/GUST-FONT-LICENSE.txt` : GUST Font License (LPPL 1.3c), polices TeX Gyre.
  Copyright 2006-2018 Bogusław Jackowski et Janusz M. Nowacki.

Ces licences autorisent la redistribution avec un logiciel, même commercial, et
l'intégration dans les documents. Les fichiers sont redistribués sans modification, sous leur nom d’origine
(source : paquets Debian/Ubuntu `fonts-croscore`, `fonts-crosextra-carlito`,
`fonts-crosextra-caladea`, `fonts-texgyre`). Seul un sous-ensemble des glyphes utilisés
est intégré dans les PDF modifiés.
