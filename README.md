# Opela — Terminal

Émulateur de terminal d'Opela, en Rust et Slint (crate `opela-terminal`).

Sous-module `apps/terminal` d'[Opela](https://github.com/Linux-LMD/opela), à construire depuis le dépôt principal :
```
git clone --recurse-submodules https://github.com/Linux-LMD/opela.git
cargo build -p opela-terminal
```

## Fonctionnalités

- Lance `$SHELL` (sinon `/bin/bash`, sinon `/bin/sh`) dans `$HOME`, avec `TERM=xterm-256color` et
  `COLORTERM=truecolor` ; la fenêtre se ferme quand le processus se termine.
- Couleurs 16 / 256 / truecolor, gras, italique, souligné, barré, inverse, curseur (bloc, barre, souligné,
  contour sans focus), écran alternatif, titre de fenêtre (OSC), historique de 5000 lignes.
- Redimensionnement de la grille avec `TIOCSWINSZ` (le programme reçoit `SIGWINCH`).
- Clavier : flèches (mode curseur d'application compris), Début/Fin, Inser/Suppr, pages, F1-F12, Ctrl+lettre,
  Alt+touche, Maj+Tab, avec les paramètres de modificateurs xterm.
- Souris : sélection (glisser), molette (historique, ou flèches sur l'écran alternatif).
- Raccourcis : Ctrl+Maj+C copier, Ctrl+Maj+V coller (collage encadré si le programme le demande, caractères de
  contrôle retirés), Maj+Page précédente/suivante pour défiler, Ctrl+Maj+Q pour quitter (Ctrl+Q appartient au
  programme).
- Thème et accent suivent les réglages (`opela::follow_settings`).

## Choix techniques

- **PTY et émulation : `alacritty_terminal`.** Fournit le PTY (`openpty`, `setsid`, terminal de contrôle, SIGCHLD
  sans course), un émulateur complet (`vte`), l'historique, l'écran alternatif et la sélection. Cela évite
  de réécrire un parseur ANSI et tout le code `unsafe` du PTY, et ce code est éprouvé. Le fil de lecture du
  PTY est celui de la bibliothèque ; l'interface est prévenue par `Event::Wakeup` (réveils regroupés) puis
  relit la grille sur son fil.
- **Rendu : modèles Slint, sans police à embarquer.** La grille est convertie (`src/render.rs`) en rectangles
  (fonds fusionnés, soulignés, curseur) et en séries de texte de même style (une `Text` Slint par série,
  en police `monospace`), positionnés en pixels d'après la taille de cellule mesurée dans la fenêtre. Les
  caractères non ASCII sont posés un par un pour garder l'alignement sur la grille. Les couleurs par défaut
  restent celles du thème. Une rasterisation dans un `SharedPixelBuffer` aurait exigé de choisir et de
  charger une police soi-même.
- **Presse-papiers : `arboard`** (Wayland `data-control`, repli X11).
- Le code est découpé en `keys.rs` (touches vers séquences), `render.rs` (grille vers éléments),
  `session.rs` (PTY et shell), `main.rs` (liaison avec la fenêtre) ; tout est testé sans écran.

## Différences avec la version Qt

- Pas de méthode de saisie (IME) dédiée : le texte saisi arrive par les touches de Slint.
- Les rapports de souris (applications comme `htop`, `vim` avec `mouse=a`) ne sont pas transmis.
- La copie dépend du protocole `data-control` de Wayland (absent de certains compositeurs) ou de X11.
